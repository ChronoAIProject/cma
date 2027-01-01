//! Keep the sign-in state of a Sandbox in step with the publication of its Agent.
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_admission_errors::ApplyError,
    agent_capacity_recovery::source::rules::single_anchor,
    agent_worker_transaction::skill_result::rules::stored_parent,
    sandbox_storage::signed,
    work_lease_update::{with_fence, OWN_RUNTIME_VERSIONS},
    work_publication, CoreStore, DOCUMENT_SCHEMA_VERSION,
};
use layer2_core::sandbox::{
    store::{apply_agent_sign_in, AgentWorkMutation, SandboxStoreError},
    Agent, AgentLogKind, Sandbox,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};

pub mod rules;
use rules::{reads_parent, sign_in_requested, written_parent, SignInEvent};

/// The Sandbox as it is stored now, and the revision that it replaced.
/// Both revisions are equal when only the fence was raised.
pub struct SignInWrite {
    pub sandbox: Sandbox,
    pub previous_revision: u64,
}

/// Repeated sign-in requests still serialize with an owner pause of the Sandbox.
// formal: blocked — Read the Sandbox, have Layer 2 apply the sign-in, and replace the Sandbox at its revision. | MongoDB driver and the row reader and writer of the caller | Decided by agent_worker_transaction::sign_in::rules::reads_parent, agent_worker_transaction::sign_in::rules::written_parent, agent_worker_transaction::skill_result::rules::stored_parent and agent_access_requests::worker_rules::exactly_one_match. | sign_in_publication::a_sign_in_request_always_writes_the_sandbox
pub async fn apply(
    store: &CoreStore,
    current: &Agent,
    mutation: &AgentWorkMutation,
    read_sandbox: fn(&Document) -> Result<Sandbox, SandboxStoreError>,
    replacement_fields: fn(&Sandbox) -> Result<Document, SandboxStoreError>,
    session: &mut ClientSession,
) -> Result<Option<SignInWrite>, ApplyError> {
    let request = requests_sign_in(mutation);
    if !reads_parent(request, current.status, mutation.agent.status) {
        return Ok(None);
    }
    let sandboxes = store.sandboxes();
    let row = sandboxes
        .find_one(doc! {"_id": current.sandbox_id.as_str()})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let row = stored_parent(row).map_err(|_| ApplyError::Domain(SandboxStoreError::NotFound))?;
    let stored = read_sandbox(&row).map_err(ApplyError::Domain)?;
    let previous_revision = stored.revision;
    let changed = apply_agent_sign_in(&stored, current, mutation).map_err(ApplyError::Domain)?;
    let Some(sandbox) = written_parent(changed, stored, request) else {
        return Ok(None);
    };
    let written = with_fence(
        &sandboxes,
        unchanged(sandbox.id.as_str(), previous_revision)?,
        Some(replacement_fields(&sandbox).map_err(ApplyError::Domain)?),
        "runtime_writer_claim_fence",
        session,
        OWN_RUNTIME_VERSIONS,
        work_publication::for_collection,
    )
    .await
    .map_err(ApplyError::Driver)?;
    if exactly_one_match(written.matched_count) {
        Ok(Some(SignInWrite {
            sandbox,
            previous_revision,
        }))
    } else {
        Err(ApplyError::Domain(SandboxStoreError::Conflict))
    }
}

// formal: core — Recognise a publication whose only event is a sign-in request. | Layer 2 Agent event type | Every other event has one common name. Also decided by agent_capacity_recovery::source::rules::single_anchor. | agent_worker_transaction::sign_in::rules::sign_in_requested
fn requests_sign_in(mutation: &AgentWorkMutation) -> bool {
    let event = single_anchor(&mutation.agent_logs).map(|entry| match entry {
        AgentLogKind::SignInRequired { .. } => SignInEvent::Required,
        _ => SignInEvent::Other,
    });
    sign_in_requested(event)
}

// formal: blocked — Select the Sandbox at the revision that was read. | BSON document builder and Kit integer conversion | A revision above Int64 is a conflict. | sign_in_publication::a_sign_in_request_always_writes_the_sandbox
fn unchanged(id: &str, revision: u64) -> Result<Document, ApplyError> {
    let revision = signed(revision, "sandbox sign-in revision")
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    Ok(doc! {
        "_id": id,
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
    })
}
