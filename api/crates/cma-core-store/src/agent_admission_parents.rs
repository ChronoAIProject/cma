//! Advance the parents of a new Agent in the transaction of its admission.
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission_errors::ApplyError,
    sandbox_storage::{retirement_child_fence::ACTION_FIELD, signed},
    work_lease_update::{replacement, with_fence, OWN_RUNTIME_VERSIONS},
    work_publication,
    work_schema::envelope::query,
    workspaces::workspace_replacement_fields,
    CoreStore, DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox, Workspace};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

const CONFLICT: ApplyError = ApplyError::Domain(SandboxStoreError::Conflict);

/// Replace the Workspace that this admission has read.
// formal: core — Replace the Workspace at its revision, and require that write. | MongoDB driver | The server counts the matched rows. | agent_access_requests::worker_rules::exactly_one_match
pub async fn advance_workspace(
    store: &CoreStore,
    previous: &Workspace,
    next: &Workspace,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let filter = workspace_unchanged(previous)?;
    let fields = workspace_replacement_fields(next).map_err(ApplyError::Domain)?;
    let advanced = store
        .workspace_rows()
        .update_one(filter, replacement(fields, OWN_RUNTIME_VERSIONS))
        .session(session)
        .await
        .map_err(ApplyError::Driver)?;
    if exactly_one_match(advanced.matched_count) {
        Ok(())
    } else {
        Err(CONFLICT)
    }
}

/// Replace the Sandbox that this admission has read, and raise its admission fence.
// formal: blocked — Replace the Sandbox at its revision, and require both writes. | MongoDB driver and the row writer of the caller | Decided by agent_access_requests::worker_rules::exactly_one_match. | agent_admission_parents::a_sandbox_is_replaced_under_its_admission_fence
pub async fn advance_sandbox(
    store: &CoreStore,
    previous: &Sandbox,
    next: &Sandbox,
    replacement_fields: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let filter = sandbox_unchanged(previous)?;
    let fields = replacement_fields(next).map_err(ApplyError::Domain)?;
    let advanced = with_fence(
        &store.sandboxes(),
        filter,
        Some(fields),
        "workspace_admission_fence",
        session,
        OWN_RUNTIME_VERSIONS,
        work_publication::for_collection,
    )
    .await
    .map_err(ApplyError::Driver)?;
    if exactly_one_match(advanced.matched_count) {
        Ok(())
    } else {
        Err(CONFLICT)
    }
}

// formal: blocked — Select the Workspace at its revision and next Worktree number, without a cleanup. | BSON document builder and Kit integer conversion | Both cleanup fields must be absent. A number above Int64 is a conflict. | agent_admission_parents::a_workspace_is_replaced_at_its_revision_and_number
fn workspace_unchanged(previous: &Workspace) -> Result<Document, ApplyError> {
    Ok(query(doc! {
        "_id": previous.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "owned_workspace_cleanup_admission_v1": { "$exists": false },
        "revision": stored(previous.revision, "workspace revision")?,
        "next_worktree_number": stored(
            previous.next_worktree_number,
            "workspace next worktree number",
        )?,
    }))
}

// formal: blocked — Select the Sandbox at its revision, without a cleanup or a retirement. | BSON document builder and Kit integer conversion | All three fields must be absent. A revision above Int64 is a conflict. | agent_admission_parents::a_sandbox_is_replaced_under_its_admission_fence
fn sandbox_unchanged(previous: &Sandbox) -> Result<Document, ApplyError> {
    Ok(doc! {
        "_id": previous.id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "channel_reuse_cleanup_execution": { "$exists": false },
        "owned_workspace_cleanup_admission_v1": { "$exists": false },
        ACTION_FIELD: { "$exists": false },
        "revision": stored(previous.revision, "sandbox revision")?,
    })
}

// formal: blocked — Convert a number for the filter; one that no row can hold is a conflict. | Kit integer conversion and Layer 2 store error | The Kit converts, and its error gets the one fixed error. | agent_admission_parents::a_number_that_no_row_can_hold_is_a_conflict
fn stored(value: u64, field: &str) -> Result<i64, ApplyError> {
    signed(value, field).map_err(|_| CONFLICT)
}
