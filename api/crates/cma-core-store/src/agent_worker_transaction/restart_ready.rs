//! End a Restart in the worker transaction that makes its Agent ready.
use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{
    store::{AgentControlTarget, AgentWorkPublicationParents, SandboxStoreError},
    Agent,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

use crate::{
    agent_admission_errors::ApplyError,
    agent_control_lineage::{
        fence::{fence_lineage, FencePurpose},
        matches_retained_runtime,
        snapshot::{load_control_snapshot, ControlSnapshot, LineageError, LineageReaders},
    },
    agent_restart_predecessor::ACTIVE_RESTART_FIELD,
    agent_restart_receipt::CONNECTION_FIELD,
    agent_restart_work::{read_work, DISPATCH_FIELD},
    agent_stop_evidence::rules::required_value,
    restart_ready_custody::{restart_ready_parent_guards, RestartParentRevisions, RestartParents},
    worktrees::rules::cas_matched_one,
    CoreStore,
};

pub mod publication;
pub mod rules;
use rules::{finished_parents_hold, finishes_restart};

/// End the Restart whose ready Agent this transaction has already written.
// formal: core — End a Restart only for the ready Agent under the parents that its worker observed, on the runtime that it came from. | MongoDB driver and BSON | Another change of the status leaves the row alone. The work of the Restart is read before the parents. Also decided by agent_worker_transaction::restart_ready::rules::finishes_restart, agent_stop_evidence::rules::required_value, restart_ready_custody::restart_ready_parent_guards and worktrees::rules::cas_matched_one. | agent_worker_transaction::restart_ready::rules::finished_parents_hold
pub async fn finish(
    (core, readers): (&CoreStore, LineageReaders),
    (row, current, next): (&Document, &Agent, &Agent),
    parents: Option<&AgentWorkPublicationParents>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    if !finishes_restart(current.status, next.status) {
        return Ok(());
    }
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let parents = required_value(parents, conflict())?;
    let restart = read_work(row, current).map_err(ApplyError::Domain)?;
    let source = required_value(restart.acceptance.source.as_ref(), conflict())?;
    let open = required_value(restart.dispatched_open.as_ref(), conflict())?;
    let operation = &restart.acceptance.operation_id;
    let target = AgentControlTarget::from(next);
    let snapshot = load_control_snapshot(core, readers, &target, session, false)
        .await
        .map_err(lineage_refusal)?;
    let observed = RestartParentRevisions {
        sandbox: parents.sandbox_revision,
        workspace: parents.workspace_revision,
        worktree: parents.worktree_revision,
    };
    let current = restart_parents(&snapshot);
    let guards = restart_ready_parent_guards(current, observed, source.worktree_revision);
    let written = || snapshot.agent == *next;
    let retained = || matches_retained_runtime(&snapshot.sandbox, source.runtime());
    if !finished_parents_hold(parents.lineage.into(), &guards, written, retained) {
        return Err(conflict());
    }
    let marker = format!("{operation}:ready");
    fence_lineage(core, &snapshot, &marker, FencePurpose::Restart, session)
        .await
        .map_err(lineage_refusal)?;
    let revision = signed(next.revision, "restart publication revision").map_err(|_| conflict())?;
    let connection = record_bson(open)
        .map_err(SandboxStoreError::Corrupt)
        .map_err(ApplyError::Domain)?;
    let restarted = doc! {
        "_id": next.id.as_str(),
        "revision": revision,
        "control_restart_active_v1.operation_id": operation,
        "control_restart_dispatch_v1.operation_id": &open.operation_id,
        "control_restart_dispatch_v1.request_sha256": &open.request_sha256,
    };
    let ended = doc! {
        "$set": {(CONNECTION_FIELD): connection},
        "$unset": {(ACTIVE_RESTART_FIELD): "", (DISPATCH_FIELD): ""},
    };
    let settled = core
        .agents()
        .update_one(restarted, ended)
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if !cas_matched_one(settled.matched_count) {
        return Err(conflict());
    }
    Ok(())
}

// formal: blocked — Borrow the parents of one snapshot for their guards. | Layer 2 Sandbox, Workspace and Worktree | Each status keeps its stored name and each number is copied unchanged. | restart_ready::a_finished_restart_needs_every_observed_parent
fn restart_parents(snapshot: &ControlSnapshot) -> RestartParents<'_> {
    let (sandbox, workspace) = (&snapshot.sandbox, &snapshot.workspace);
    RestartParents {
        sandbox_status: sandbox.status.as_str(),
        workspace_status: workspace.status.as_str(),
        worktree_status: snapshot.worktree.status.name(),
        sandbox_revision: sandbox.revision,
        workspace_revision: workspace.revision,
        worktree_revision: snapshot.worktree.revision,
        has_operation: sandbox.operation_lease().is_some(),
        has_checkpoint: sandbox.lifecycle.checkpoint_capture.is_some(),
        credential_delivered: sandbox.credential.delivered,
    }
}

/// Report parents that no longer fit a worker publication.
#[doc(hidden)]
// formal: blocked — Report damaged receipts as damaged, other parents as a conflict, and keep the driver error. | Lineage error with a MongoDB driver payload | Each of the three categories has its own answer. | restart_ready::each_lineage_error_keeps_its_category
pub fn lineage_refusal(error: LineageError) -> ApplyError {
    match error {
        LineageError::Driver(error) => ApplyError::Driver(error),
        LineageError::ReceiptCorrupt(detail) => {
            ApplyError::Domain(SandboxStoreError::Corrupt(detail))
        }
        LineageError::Domain(_) => ApplyError::Domain(SandboxStoreError::Conflict),
    }
}
