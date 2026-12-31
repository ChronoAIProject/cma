//! Advance the Agent controls admitted by one guarded Workspace removal.

use cma_operation_runner::removal::{removal_cascade, RemovalCascade};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::ActiveOpLease;
use layer2_core::sandbox::store::{
    AgentControlResult, AgentControlTarget, AgentDeleteRequest, AgentStopRequest,
    SandboxStoreError, MAX_PAGE_SIZE,
};
use layer2_core::sandbox::{Agent, AgentStopReason, Sandbox, SandboxStatus, Workspace};
use layer2_core::SandboxId;
use mongodb::{
    bson::{doc, Bson, Document},
    Client, Collection,
};

use crate::agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError};
use crate::owner_hierarchy::unavailable;
use crate::sandbox_storage::{retirement_receipt::TRANSACTION_ATTEMPTS, signed};
use crate::transaction_terminal::publication::{commit_transaction, CommitOutcome};
use crate::transaction_terminal::GuardedTerminal as _;
use crate::work_claim_authority::workspace_claim;
use crate::workspace_admission_retry::ApplyError;
use crate::workspace_numbered_renewal::live_workspace_operation_claim;
use crate::workspace_removal_children::RemovalChildren;
use crate::worktrees::rules::cas_matched_one;
use crate::CoreStore;
use cma_kit_mongo::{retry::contention_backoff, transactions::is_transient};

pub mod rules;
use rules::{
    another_page_follows, attempt_is_repeated, cascade_custody_terms, cascade_parent_terms,
    child_control, origin_is_unchanged, phase_proof, removal_may_cascade, rollback_is_fencing,
    AttemptFailure, CascadeParent, ChildControl, CustodyTerm, ParentTerm, PhaseGuard,
};

/// Stage one control of a child in the transaction of the removal. `C` is the store of the application.
pub type StageControl<C, R> =
    for<'a, 's> fn(
        &'a C,
        &'a mut TransactionScope<'s>,
        R,
        &'a ActiveOpLease,
    ) -> BoxFuture<'a, Result<AgentControlResult, TransactionLogError>>;

/// The two controls that a removal gives to its children, with the store they run on.
pub struct ChildControls<'c, C> {
    pub store: &'c C,
    pub stop: StageControl<C, AgentStopRequest>,
    pub delete: StageControl<C, AgentDeleteRequest>,
}

/// Read a stored Sandbox.
pub type ReadSandbox = fn(&Document) -> Result<Sandbox, SandboxStoreError>;

/// Read the exact children of the removal from the Worktree and Agent rows of its snapshot.
pub type ParseChildren =
    fn(&Workspace, Vec<Document>, Vec<Document>) -> Result<RemovalChildren, ApplyError>;

/// One claimed removal as its worker read it.
#[derive(Clone, Copy)]
pub struct ClaimedRemoval<'a> {
    pub workspace: &'a Workspace,
    pub parent: &'a Sandbox,
    pub lease: &'a ActiveOpLease,
    pub at: &'a str,
}

enum CascadeProgress {
    Terminal(Vec<Agent>),
    Pending { admitted: bool },
}

/// Return the children once all are final. Otherwise stage their next controls and return nothing.
/// `wake` runs after the commit of a newly scheduled control.
// formal: core — Advance one removal in at most the shared number of attempts. | MongoDB client, session and task-local work authority | The Kit reports a transient driver error and the outcome of the commit. No new transaction starts after an uncertain commit. Also decided by workspace_removal_cascade::rules::attempt_is_repeated. | workspace_removal_cascade::rules::removal_may_cascade
pub async fn advance<C: Sync>(
    client: &Client,
    store: &CoreStore,
    removal: ClaimedRemoval<'_>,
    read_sandbox: ReadSandbox,
    parse_children: ParseChildren,
    controls: ChildControls<'_, C>,
    wake: impl FnOnce(&SandboxId),
) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
    let ClaimedRemoval {
        workspace,
        parent,
        lease,
        ..
    } = removal;
    if !removal_may_cascade(CascadeParent {
        kind: lease.op_kind,
        status: parent.status,
        sandbox: parent.id.as_str(),
        claimed_sandbox: workspace.sandbox_id.as_str(),
        owner: parent.owner.as_str(),
        claimed_owner: workspace.owner.as_str(),
    }) {
        return Err(SandboxStoreError::Conflict);
    }

    for attempt in 0..TRANSACTION_ATTEMPTS {
        contention_backoff(attempt).await;
        let mut session = client.start_session().await.map_err(unavailable)?;
        let mut scope = match TransactionScope::start(&mut session).await {
            Ok(scope) => scope,
            Err(error) => {
                if attempt_is_repeated(AttemptFailure::Driver {
                    transient: is_transient(&error),
                }) {
                    continue;
                }
                return Err(unavailable(error));
            }
        };
        let result = advance_in_scope(
            store,
            &mut scope,
            removal,
            read_sandbox,
            parse_children,
            &controls,
        )
        .await;
        let session = scope.release();
        let progress = match result {
            Ok(progress) => progress,
            Err(error) => {
                let _ = session.abort_guarded().await;
                let failure = match &error {
                    ApplyError::Domain(_) => AttemptFailure::Refused,
                    ApplyError::Driver(error) | ApplyError::Retry(error) => {
                        AttemptFailure::Driver {
                            transient: is_transient(error),
                        }
                    }
                };
                if attempt_is_repeated(failure) {
                    continue;
                }
                return Err(match error {
                    ApplyError::Domain(error) => error,
                    ApplyError::Driver(error) | ApplyError::Retry(error) => unavailable(error),
                });
            }
        };
        match commit_transaction(session).await {
            CommitOutcome::Committed => match progress {
                CascadeProgress::Terminal(agents) => return Ok(Some(agents)),
                CascadeProgress::Pending { admitted } => {
                    if admitted {
                        wake(&parent.id);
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

// formal: core — Prove the custody and the victims of one removal in the caller's transaction, lock both parents and stage the child controls. | MongoDB transaction, BSON and domain aggregates | Sandbox equality decides whether the parent is the one that was read. Also decided by cma_operation_runner::removal::removal_cascade, workspace_removal_cascade::rules::rollback_is_fencing, worktrees::rules::cas_matched_one. | workspace_removal_cascade::rules::origin_is_unchanged
async fn advance_in_scope<C: Sync>(
    store: &CoreStore,
    scope: &mut TransactionScope<'_>,
    removal: ClaimedRemoval<'_>,
    read_sandbox: ReadSandbox,
    parse_children: ParseChildren,
    controls: &ChildControls<'_, C>,
) -> Result<CascadeProgress, ApplyError> {
    let ClaimedRemoval {
        workspace,
        parent,
        lease,
        at,
    } = removal;
    let filter = custody_filter(workspace, lease)?;
    let row = scope
        .find_one(&store.workspace_rows(), filter.clone())
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    let current_lease: ActiveOpLease = mongodb::bson::deserialize_from_document(
        row.get_document("op_lease")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?
            .clone(),
    )
    .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))?;
    if !origin_is_unchanged(current_lease.originating_fence(), lease.originating_fence()) {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let parent_filter = parent_filter(parent)?;
    let parent_row = scope
        .find_one(&store.sandboxes(), parent_filter.clone())
        .await
        .map_err(ApplyError::Driver)?
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    if read_sandbox(&parent_row).map_err(ApplyError::Domain)? != *parent {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let trees = workspace_rows(scope, &store.worktree_rows(), workspace).await?;
    let agents = workspace_rows(scope, &store.agents(), workspace).await?;
    let children = parse_children(workspace, trees, agents)?;
    match removal_cascade(
        children.matches_admitted(row.get_document("workspace_removal_victims").ok()),
        children.is_terminal(),
        rollback_is_fencing(lease.phase),
    ) {
        RemovalCascade::Refuse => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        RemovalCascade::Terminal => return Ok(CascadeProgress::Terminal(children.agents)),
        RemovalCascade::WaitForFinality => return Ok(CascadeProgress::Pending { admitted: false }),
        RemovalCascade::StageChildControls => {}
    }

    let locked_parent = scope
        .update_one(
            &store.sandboxes(),
            parent_filter,
            doc! {"$inc": {"workspace_admission_fence": 1_i64}},
        )
        .await
        .map_err(ApplyError::Driver)?;
    let locked_workspace = scope
        .update_one(
            &store.workspace_rows(),
            filter,
            doc! {"$inc": {"removal_lock_fence": 1_i64}},
        )
        .await
        .map_err(ApplyError::Driver)?;
    if !cas_matched_one(locked_parent.matched_count)
        || !cas_matched_one(locked_workspace.matched_count)
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let admitted = stage_child_controls(
        controls,
        scope,
        &current_lease,
        parent.status,
        &children.agents,
        at,
    )
    .await?;
    Ok(CascadeProgress::Pending { admitted })
}

/// The caller holds the locks of the Sandbox and the Workspace and has proved the exact victims.
// formal: core — Stage the next control of every child in order and report whether one was newly scheduled. | Agent control transaction of the application | A control that was scheduled before counts as not admitted here. | workspace_removal_cascade::rules::child_control
pub async fn stage_child_controls<C: Sync>(
    controls: &ChildControls<'_, C>,
    scope: &mut TransactionScope<'_>,
    lease: &ActiveOpLease,
    parent_status: SandboxStatus,
    children: &[Agent],
    at: &str,
) -> Result<bool, ApplyError> {
    let mut admitted = false;
    for child in children {
        let selected = Workspace::removal_agent_action(parent_status, child.status);
        let staged = match child_control(parent_status, child.status, selected) {
            ChildControl::Nothing => continue,
            ChildControl::Stop => {
                let request = AgentStopRequest {
                    target: AgentControlTarget::from(child),
                    reason: AgentStopReason::Owner,
                    requested_at: at.to_owned(),
                };
                (controls.stop)(controls.store, scope, request, lease)
            }
            ChildControl::Delete => {
                let request = AgentDeleteRequest {
                    target: AgentControlTarget::from(child),
                    requested_at: at.to_owned(),
                };
                (controls.delete)(controls.store, scope, request, lease)
            }
            ChildControl::Refuse => return Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        };
        let result = staged.await.map_err(|error| match error {
            TransactionLogError::Domain(error) => ApplyError::Domain(error),
            TransactionLogError::Driver(error) => ApplyError::Driver(error),
        })?;
        admitted |= matches!(result, AgentControlResult::Scheduled(_));
    }
    Ok(admitted)
}

/// The stored Workspace of the claimed removal, under its live claim and in its claimed phase.
// formal: core — Write each condition under its stored path. | BSON Document and MongoDB expressions | The work claim and the live operation claim come from their own rules. Also decided by workspace_removal_cascade::rules::phase_proof, cma_kit_mongo::integer::signed_value. | workspace_removal_cascade::rules::cascade_custody_terms
pub fn custody_filter(
    workspace: &Workspace,
    lease: &ActiveOpLease,
) -> Result<Document, ApplyError> {
    let claim = workspace_claim(workspace).map_err(ApplyError::Domain)?;
    let phase = phase_proof(lease.phase);
    let guard = match phase.guard {
        PhaseGuard::DeadlineIsAhead => {
            doc! {"$expr": {"$gt": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]}}
        }
        PhaseGuard::TargetIsPinned => doc! {"workspace_effect_target": {"$type": "object"}},
    };
    let stored = |value| {
        signed(value, "Workspace removal number")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))
    };
    let mut custody = Document::new();
    for term in cascade_custody_terms() {
        match term {
            CustodyTerm::Revision => custody.insert("revision", stored(workspace.revision)?),
            CustodyTerm::Status(status) => custody.insert("status", status),
            CustodyTerm::Kind(kind) => custody.insert("op_lease.op_kind", kind),
            CustodyTerm::Operation => custody.insert("op_lease.op_id", &lease.op_id),
            CustodyTerm::Fence => custody.insert("op_lease.op_fence", stored(lease.op_fence)?),
            CustodyTerm::Member => custody.insert("op_lease.owner_member", &lease.owner_member),
            CustodyTerm::Phase => custody.insert("op_lease.phase", phase.stored),
            CustodyTerm::Deadline => {
                custody.insert("op_lease.deadline_at_ms", lease.deadline_at_ms)
            }
        };
    }
    custody.insert("$expr", live_workspace_operation_claim());
    Ok(doc! {"$and": [claim, guard, custody]})
}

/// The stored Sandbox of the removal, exactly as it was read.
// formal: core — Write each condition under its stored path. | BSON Document | A null condition also matches a missing field. Also decided by cma_kit_mongo::integer::signed_value. | workspace_removal_cascade::rules::cascade_parent_terms
pub fn parent_filter(parent: &Sandbox) -> Result<Document, ApplyError> {
    let stored = |value| {
        signed(value, "Workspace removal number")
            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))
    };
    let mut filter = Document::new();
    for term in cascade_parent_terms() {
        match term {
            ParentTerm::Id => filter.insert("_id", parent.id.as_str()),
            ParentTerm::Owner => filter.insert("owner", parent.owner.as_str()),
            ParentTerm::Status(status) => filter.insert("status", status),
            ParentTerm::Revision => filter.insert("revision", stored(parent.revision)?),
            ParentTerm::Absent(field) => filter.insert(field, doc! {"$exists": false}),
            ParentTerm::Unset(field) => filter.insert(field, Bson::Null),
        };
    }
    Ok(filter)
}

// formal: core — Read every child row of the Workspace in the order of its ID. | MongoDB cursor and BSON Document | A full page needs the ID of its last row, and the next page starts after it. | workspace_removal_cascade::rules::another_page_follows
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
        let more = another_page_follows(page.len(), MAX_PAGE_SIZE);
        if more {
            let next = page
                .last()
                .and_then(|row| row.get_str("_id").ok())
                .ok_or_else(|| {
                    ApplyError::Domain(SandboxStoreError::Corrupt(
                        "Workspace removal child lineage is inconsistent".into(),
                    ))
                })?;
            filter.insert("_id", doc! {"$gt": next});
        }
        rows.extend(page);
        if !more {
            return Ok(rows);
        }
    }
}
