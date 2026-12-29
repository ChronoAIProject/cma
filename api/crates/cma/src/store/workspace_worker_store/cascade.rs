//! Advance the Agent controls admitted by one guarded Workspace removal.

use crate::store::agent_control_receipt::ControlRequest;
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome, MongoSandboxStore};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::workspace_admission::{
    commit::{live_workspace_operation_claim, parse_removal_children},
    ApplyError,
};
use cma_operation_runner::removal::{removal_cascade, RemovalCascade};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlTarget, AgentDeleteRequest, AgentStopRequest,
    SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::{
    Agent, AgentStatus, AgentStopReason, Sandbox, SandboxStatus, Workspace,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::Collection;

use super::TRANSACTION_ATTEMPTS;

enum CascadeProgress {
    Terminal(Vec<Agent>),
    Pending { admitted: bool },
}

pub(super) async fn advance(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
    if lease.op_kind != MajorOpKind::RemoveWorkspace
        || parent.status != SandboxStatus::Active
        || parent.id != workspace.sandbox_id
        || parent.owner != workspace.owner
    {
        return Err(SandboxStoreError::Conflict);
    }

    for attempt in 0..TRANSACTION_ATTEMPTS {
        crate::store::contention::backoff(attempt).await;
        let mut session = store.client.start_session().await.map_err(unavailable)?;
        let mut scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) if crate::store::sandbox_mongo::is_transient(&error) => continue,
            Err(error) => return Err(unavailable(error)),
        };
        let result = advance_in_scope(store, &mut scope, workspace, parent, lease, at).await;
        let session = scope.release();
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                let _ = session.abort_guarded().await;
                match error {
                    ApplyError::Driver(error) | ApplyError::Retry(error)
                        if crate::store::sandbox_mongo::is_transient(&error) =>
                    {
                        continue;
                    }
                    ApplyError::Domain(error) => return Err(error),
                    ApplyError::Driver(error) | ApplyError::Retry(error) => {
                        return Err(unavailable(error));
                    }
                }
            }
        };
        match commit_transaction(session).await {
            CommitOutcome::Committed => match result {
                CascadeProgress::Terminal(agents) => return Ok(Some(agents)),
                CascadeProgress::Pending { admitted } => {
                    if admitted {
                        store.notify_agent_admitted(&parent.id);
                    }
                    return Ok(None);
                }
            },
            CommitOutcome::Retry(_) => continue,
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                return Err(unavailable(error));
            }
        }
    }
    Err(SandboxStoreError::Conflict)
}

async fn advance_in_scope(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<CascadeProgress, ApplyError> {
    let workspace_fence = crate::store::work_claim_authority::workspace_claim(workspace)
        .map_err(ApplyError::Domain)?;
    let (phase, phase_guard) = match lease.phase {
        OpExecPhase::Executing => (
            "executing",
            doc! {"$expr": {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]}},
        ),
        OpExecPhase::FencingRollback => (
            "fencing_rollback",
            doc! {"workspace_effect_target": {"$type": "object"}},
        ),
    };
    let filter = doc! {"$and": [workspace_fence, phase_guard, {
        "revision": revision(workspace.revision)?,
        "status": "removing",
        "op_lease.op_kind": "remove_workspace",
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_fence": revision(lease.op_fence)?,
        "op_lease.owner_member": &lease.owner_member,
        "op_lease.phase": phase,
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
        "$expr": live_workspace_operation_claim(),
    }]};
    let row = scope
        .find_one(&store.workspaces, filter.clone())
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let current_lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        row.get_document("op_lease")
            .map_err(|_| conflict())?
            .clone(),
    )
    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    if current_lease.originating_fence() != lease.originating_fence() {
        return Err(conflict());
    }
    let parent_filter = doc! {
        "_id": parent.id.as_str(),
        "owner": parent.owner.as_str(),
        "status": "active",
        "revision": revision(parent.revision)?,
        "ledger_maintenance": {"$exists": false},
        "record.lifecycle.checkpoint_capture": Bson::Null,
    };
    let parent_row = scope
        .find_one(&store.sandboxes, parent_filter.clone())
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    if crate::store::sandboxes::read_sandbox(&parent_row).map_err(ApplyError::Domain)? != *parent {
        return Err(conflict());
    }
    let trees = workspace_rows(scope, &store.worktrees, workspace).await?;
    let agents = workspace_rows(scope, &store.agents, workspace).await?;
    let children = parse_removal_children(workspace, trees, agents)?;
    match removal_cascade(
        children.matches_admitted(row.get_document("workspace_removal_victims").ok()),
        children.is_terminal(),
        lease.phase == OpExecPhase::FencingRollback,
    ) {
        RemovalCascade::Refuse => return Err(conflict()),
        RemovalCascade::Terminal => return Ok(CascadeProgress::Terminal(children.agents)),
        RemovalCascade::WaitForFinality => return Ok(CascadeProgress::Pending { admitted: false }),
        RemovalCascade::StageChildControls => {}
    }

    let locked_parent = scope
        .update_one(
            &store.sandboxes,
            parent_filter,
            doc! {"$inc": {"workspace_admission_fence": 1_i64}},
        )
        .await
        .map_err(ApplyError::Driver)?;
    let locked_workspace = scope
        .update_one(
            &store.workspaces,
            filter,
            doc! {"$inc": {"removal_lock_fence": 1_i64}},
        )
        .await
        .map_err(ApplyError::Driver)?;
    if locked_parent.matched_count != 1 || locked_workspace.matched_count != 1 {
        return Err(conflict());
    }
    let admitted = stage_child_controls(
        store,
        scope,
        &current_lease,
        parent.status,
        &children.agents,
        at,
    )
    .await?;
    Ok(CascadeProgress::Pending { admitted })
}

pub(in crate::store) async fn stage_child_controls(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    lease: &ActiveOpLease,
    parent_status: SandboxStatus,
    children: &[Agent],
    at: &str,
) -> Result<bool, ApplyError> {
    let mut admitted = false;
    for child in children {
        let kind = match (parent_status, child.status) {
            (SandboxStatus::Active, AgentStatus::Stopping) => Some(MajorOpKind::StopAgent),
            (SandboxStatus::Active, AgentStatus::Deleting) => Some(MajorOpKind::DeleteAgent),
            _ => Workspace::removal_agent_action(parent_status, child.status),
        };
        let Some(kind) = kind else { continue };
        let target = AgentControlTarget::from(child);
        let request = match kind {
            MajorOpKind::StopAgent => ControlRequest::Stop(AgentStopRequest {
                target,
                reason: AgentStopReason::Owner,
                requested_at: at.to_owned(),
            }),
            MajorOpKind::DeleteAgent => ControlRequest::Delete(AgentDeleteRequest {
                target,
                requested_at: at.to_owned(),
            }),
            _ => return Err(conflict()),
        };
        let result = store
            .stage_workspace_child_control(scope, request, lease)
            .await
            .map_err(|error| match error {
                TransactionLogError::Domain(error) => ApplyError::Domain(error),
                TransactionLogError::Driver(error) => ApplyError::Driver(error),
            })?;
        admitted |= matches!(result, AgentControlResult::Scheduled(_));
    }
    Ok(admitted)
}

async fn workspace_rows(
    scope: &mut TransactionScope<'_>,
    collection: &Collection<Document>,
    workspace: &Workspace,
) -> Result<Vec<Document>, ApplyError> {
    let mut rows = Vec::new();
    let mut filter = doc! {"workspace_id": workspace.id.as_str()};
    loop {
        let page = scope
            .find_page(
                collection,
                filter.clone(),
                doc! {"_id": 1},
                MAX_PAGE_SIZE.into(),
            )
            .await
            .map_err(ApplyError::Driver)?;
        let full = page.len() == usize::from(MAX_PAGE_SIZE);
        if full {
            let next = page
                .last()
                .and_then(|row| row.get_str("_id").ok())
                .ok_or_else(invalid_lineage)?;
            filter.insert("_id", doc! {"$gt": next});
        }
        rows.extend(page);
        if !full {
            return Ok(rows);
        }
    }
}

fn revision(value: u64) -> Result<i64, ApplyError> {
    i64::try_from(value).map_err(|_| conflict())
}

fn conflict() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Conflict)
}

fn invalid_lineage() -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(
        "Workspace removal child lineage is inconsistent".into(),
    ))
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
