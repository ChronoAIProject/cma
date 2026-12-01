//! Advance the Agent controls admitted by one guarded Workspace removal.

use crate::store::agent_control_receipt::ControlRequest;
use crate::store::agent_log_integrity::TransactionLogError;
use crate::store::agent_log_segments::transaction_scope::TransactionScope;
use crate::store::sandbox_mongo::{commit_transaction, CommitOutcome, MongoSandboxStore};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::work_publication::FenceError;
use crate::store::workspace_admission::{
    commit::{live_workspace_operation_claim, RemovalChildren},
    ApplyError,
};
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentControlTarget, AgentDeleteRequest, AgentStopRequest, SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::{
    Agent, AgentStatus, AgentStopReason, Sandbox, SandboxStatus, Workspace,
};
use mongodb::bson::{doc, Bson, Document};
use mongodb::Collection;

use super::TRANSACTION_ATTEMPTS;

pub(super) async fn advance(
    store: &MongoSandboxStore,
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
    if lease.op_kind != MajorOpKind::RemoveWorkspace
        || lease.phase != OpExecPhase::Executing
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
            CommitOutcome::Committed => return Ok(result),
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
) -> Result<Option<Vec<Agent>>, ApplyError> {
    scope
        .fence_ordinary_work(store)
        .await
        .map_err(|error| match error {
            FenceError::Domain(error) => ApplyError::Domain(error),
            FenceError::Driver(error) => ApplyError::Driver(error),
        })?;

    let workspace_fence = crate::store::work_claim_authority::workspace_claim(workspace)
        .map_err(ApplyError::Domain)?;
    let filter = doc! {"$and": [workspace_fence, {
        "revision": revision(workspace.revision)?,
        "status": "removing",
        "op_lease.op_kind": "remove_workspace",
        "op_lease.op_id": &lease.op_id,
        "op_lease.op_fence": revision(lease.op_fence)?,
        "op_lease.owner_member": &lease.owner_member,
        "op_lease.phase": "executing",
        "op_lease.deadline_at_ms": lease.deadline_at_ms,
        "$expr": {"$and": [
            live_workspace_operation_claim(),
            {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]},
        ]},
    }]};
    let row = scope
        .find_one(&store.workspaces, filter.clone())
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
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
    let children = read_children(store, scope, workspace).await?;
    if row.get_document("workspace_removal_victims").ok() != Some(&children.identities()) {
        return Err(conflict());
    }
    if children.is_terminal() {
        return Ok(Some(children.agents));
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
    stage_child_controls(store, scope, lease, parent.status, &children.agents, at).await?;
    Ok(None)
}

pub(in crate::store) async fn stage_child_controls(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    lease: &ActiveOpLease,
    parent_status: SandboxStatus,
    children: &[Agent],
    at: &str,
) -> Result<(), ApplyError> {
    for child in children {
        let Some(kind) = Workspace::removal_agent_action(parent_status, child.status) else {
            continue;
        };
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
        store
            .stage_workspace_child_control(scope, request, lease)
            .await
            .map_err(|error| match error {
                TransactionLogError::Domain(error) => ApplyError::Domain(error),
                TransactionLogError::Driver(error) => ApplyError::Driver(error),
            })?;
    }
    Ok(())
}

async fn read_children(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    workspace: &Workspace,
) -> Result<RemovalChildren, ApplyError> {
    let worktrees = workspace_rows(scope, &store.worktrees, workspace).await?;
    let agents = workspace_rows(scope, &store.agents, workspace).await?;

    let mut children = RemovalChildren {
        agents: Vec::with_capacity(agents.len()),
        worktrees: Default::default(),
    };
    for row in worktrees {
        let tree = crate::store::worktrees::read_worktree(&row).map_err(ApplyError::Domain)?;
        if tree.workspace_id != workspace.id
            || tree.owner != workspace.owner
            || tree.sandbox_id != workspace.sandbox_id
        {
            return Err(invalid_lineage());
        }
        children.worktrees.insert(tree.id.clone(), tree);
    }
    for row in agents {
        let agent = crate::store::agents::read_agent(&row).map_err(ApplyError::Domain)?;
        if agent.workspace_id != workspace.id
            || agent.owner != workspace.owner
            || agent.sandbox_id != workspace.sandbox_id
            || (agent.status != AgentStatus::Deleted
                && children
                    .worktrees
                    .get(&agent.worktree_id)
                    .is_none_or(|tree| tree.agent_id.as_ref() != Some(&agent.id)))
        {
            return Err(invalid_lineage());
        }
        children.agents.push(agent);
    }
    Ok(children)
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
