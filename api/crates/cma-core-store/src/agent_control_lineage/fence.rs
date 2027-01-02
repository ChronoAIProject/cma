//! Hold the parents of an Agent control against every change since they were read.
use cma_kit_mongo::signed;
use layer2_core::sandbox::{store::AgentControlStoreError, AgentOrigin, SandboxOrigin};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::{
    no_open_record, runs_stop,
    snapshot::{ControlSnapshot, LineageError},
};
use crate::{
    sandbox_storage::retirement_child_fence::ACTION_FIELD,
    work_claim_authority::without_ledger_maintenance, work_schema::envelope,
    worktrees::rules::cas_matched_one, CoreStore, DOCUMENT_SCHEMA_VERSION,
};

#[doc(hidden)]
pub mod rules;
pub use rules::FencePurpose;
use rules::{parent_guard, stop_permitted, undispatched_lineage, UndispatchedRows};

/// The operation that wrote a parent last on behalf of an Agent control.
const CONTROL_MARKER_FIELD: &str = "last_agent_control_operation";

/// Report a lineage whose Agent was never asked to open, so that a control settles without a runtime.
// formal: core — Report a new lineage of one lifecycle operation that never opened. | Layer 2 aggregates | Borrow the operation of both origins, each status and the profile slot of the Workspace. | agent_control_lineage::fence::rules::undispatched_lineage
pub fn undispatched(snapshot: &ControlSnapshot) -> bool {
    undispatched_lineage(UndispatchedRows {
        agent_operation: match &snapshot.agent.origin {
            AgentOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
            _ => None,
        },
        sandbox_operation: match &snapshot.sandbox.origin {
            SandboxOrigin::Lifecycle { operation_id } => Some(operation_id.as_str()),
            _ => None,
        },
        sandbox: snapshot.sandbox.status,
        profile_slot: snapshot.workspace.bootstrap_profile_slot(),
        profile_matches: snapshot
            .workspace
            .origin_matches_sandbox_profile(&snapshot.sandbox),
        worktree: snapshot.worktree.status,
        never_opened: no_open_record(&snapshot.row, &snapshot.agent),
    })
}

/// Report whether a Stop may run beside the present work of the Workspace.
// formal: core — Permit a Stop by the status of its Workspace. | Layer 2 aggregates | A Workspace in preparation permits only the local claim of an Agent that never opened. | agent_control_lineage::fence::rules::stop_permitted
pub fn workspace_permits_stop(snapshot: &ControlSnapshot, local_claim: bool) -> bool {
    stop_permitted(
        snapshot.workspace.status,
        local_claim,
        undispatched(snapshot),
    )
}

/// Write the marker of one control into each parent that is still the one it read.
// formal: core — Hold the Worktree, the Workspace and the Sandbox of a control in this order. | MongoDB driver and BSON | Refuse a Stop before the first write, name what each parent must still show, and stop at the first parent that changed. | agent_control_lineage::fence::rules::parent_guard
pub async fn fence_lineage(
    store: &CoreStore,
    snapshot: &ControlSnapshot,
    operation_id: &str,
    purpose: FencePurpose,
    session: &mut ClientSession,
) -> Result<(), LineageError> {
    let (agent, workspace) = (&snapshot.agent, &snapshot.workspace);
    let stopping = runs_stop(agent, operation_id);
    let guard = parent_guard(purpose, stopping, workspace.status, undispatched(snapshot))
        .ok_or_else(conflict)?;
    let revision = counter(snapshot.worktree.revision, "worktree revision")?;
    let filter = doc! {
        "_id": snapshot.worktree.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
        "workspace_id": agent.workspace_id.as_str(),
        "sandbox_id": agent.sandbox_id.as_str(),
        "owner": agent.owner.as_str(),
        "record.agent_id": agent.id.as_str(),
    };
    mark(store.worktree_rows(), filter, operation_id, session).await?;

    let revision = counter(workspace.revision, "workspace revision")?;
    let mut filter = doc! {
        "_id": workspace.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
        "sandbox_id": agent.sandbox_id.as_str(),
        "owner": agent.owner.as_str(),
    };
    if guard.names_status {
        filter.insert("status", workspace.status.as_str());
    }
    let filter = parent_filter(filter, guard.needs_active);
    mark(store.workspace_rows(), filter, operation_id, session).await?;

    let revision = counter(snapshot.sandbox.revision, "sandbox revision")?;
    let filter = doc! {
        "_id": snapshot.sandbox.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
        "owner": agent.owner.as_str(),
    };
    let mut filter = parent_filter(filter, guard.needs_active);
    if guard.needs_active {
        filter.insert(ACTION_FIELD, doc! {"$exists": false});
    }
    let filter = without_ledger_maintenance(filter);
    mark(store.sandboxes(), filter, operation_id, session).await
}

/// Replaying the same marker must still take a write conflict with a parent
/// transition that changes the snapshot's revision or lineage.
// formal: core — Write the marker and count the write, and refuse a parent that did not match. | MongoDB driver and BSON | The counter changes the row even when the marker is the same. | worktrees::rules::cas_matched_one
async fn mark(
    rows: Collection<Document>,
    filter: Document,
    operation_id: &str,
    session: &mut ClientSession,
) -> Result<(), LineageError> {
    let mutation = doc! {
        "$set": { CONTROL_MARKER_FIELD: operation_id },
        "$inc": { "agent_control_write_sequence": 1i64 },
    };
    let result = rows
        .update_one(filter, mutation)
        .session(session)
        .await
        .map_err(LineageError::Driver)?;
    if cas_matched_one(result.matched_count) {
        Ok(())
    } else {
        Err(conflict())
    }
}

// formal: blocked — Name the cleanups that an active parent does not have, and accept both envelope versions. | BSON document | Decided by agent_control_lineage::fence::rules::parent_guard. | control_parents::each_purpose_names_what_its_parents_must_show
fn parent_filter(mut filter: Document, needs_active: bool) -> Document {
    if needs_active {
        filter.insert("channel_reuse_cleanup_execution", doc! {"$exists": false});
        filter.insert(
            "owned_workspace_cleanup_admission_v1",
            doc! {"$exists": false},
        );
    }
    envelope::query(filter)
}

// formal: blocked — Write a revision as the stored number, or refuse the control. | Kit integer conversion | The text of the conversion is not returned. | control_parents::a_revision_beyond_the_stored_number_refuses_the_control
fn counter(revision: u64, field: &str) -> Result<i64, LineageError> {
    signed(revision, field).map_err(|_| conflict())
}

// formal: no decision — Name the refusal of a lineage that changed.
fn conflict() -> LineageError {
    LineageError::Domain(AgentControlStoreError::Conflict)
}
