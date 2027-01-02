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

pub mod rules;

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

// formal: core — Select the admitted Workspace at its revision and next Worktree number. | BSON document builder and Kit integer conversion | Render the proved exact coordinates and absence requirements in one atomic condition. | agent_admission_parents::rules::parent_guard
fn workspace_unchanged(previous: &Workspace) -> Result<Document, ApplyError> {
    let revision = stored(previous.revision, "workspace revision")?;
    let next = stored(
        previous.next_worktree_number,
        "workspace next worktree number",
    )?;
    Ok(query(parent_filter(rules::parent_guard(
        previous.id.as_str(),
        DOCUMENT_SCHEMA_VERSION,
        revision,
        rules::AdmissionParent::Workspace(next),
    ))))
}

// formal: core — Select the admitted Sandbox at its revision and without an active cleanup or retirement. | BSON document builder and Kit integer conversion | Pass the proved exact coordinates and absence requirements to the atomic write. | agent_admission_parents::rules::parent_guard
fn sandbox_unchanged(previous: &Sandbox) -> Result<Document, ApplyError> {
    let revision = stored(previous.revision, "sandbox revision")?;
    Ok(parent_filter(rules::parent_guard(
        previous.id.as_str(),
        DOCUMENT_SCHEMA_VERSION,
        revision,
        rules::AdmissionParent::Sandbox,
    )))
}

// formal: blocked — Encode the exact compare-and-set and its absent fields. | BSON document | The plan supplies the original ID, schema and revision, the two absent cleanup fields and the resource-specific condition. | agent_admission_parents::a_workspace_is_replaced_at_its_revision_and_number
fn parent_filter(guard: rules::ParentGuard<'_>) -> Document {
    let mut filter = doc! { "_id": guard.id, "document_schema_version": guard.schema };
    for field in guard.cleanup_fields {
        filter.insert(field, doc! {"$exists": false});
    }
    if guard.retirement_absent {
        filter.insert(ACTION_FIELD, doc! {"$exists": false});
    }
    filter.insert("revision", guard.revision);
    if let Some(number) = guard.worktree {
        filter.insert("next_worktree_number", number);
    }
    filter
}

// formal: blocked — Convert a number for the filter; one that no row can hold is a conflict. | Kit integer conversion and Layer 2 store error | The Kit converts, and its error gets the one fixed error. | agent_admission_parents::a_number_that_no_row_can_hold_is_a_conflict
fn stored(value: u64, field: &str) -> Result<i64, ApplyError> {
    signed(value, field).map_err(|_| CONFLICT)
}
