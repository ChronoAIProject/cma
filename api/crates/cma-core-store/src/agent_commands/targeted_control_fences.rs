//! Retained output and resource fences for targeted Agent controls.

use cma_kit_mongo::{record_bson, signed};
use layer2_core::sandbox::{
    agent_io::{AdmittedAgentCommand, CommandLedgerError},
    Sandbox,
};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use super::{queued_resource_fences::rules::matched_resource, ApplyError};
use crate::DOCUMENT_SCHEMA_VERSION;

#[doc(hidden)]
pub mod rules;

use rules::{next_response_fence, resource_order, ResourceFence, ResponseFenceField};

#[derive(Debug)]
pub enum ResourceWriteError {
    Agent(ApplyError),
    Sandbox(ApplyError),
    SandboxRevision,
}

// formal: core — Fence the exact Agent before the exact Sandbox on the caller's session. | MongoDB driver | Carry each guarded write and refusal with its original resource identity. | agent_commands::targeted_control_fences::rules::resource_order
pub async fn resources(
    agents: &Collection<Document>,
    sandboxes: &Collection<Document>,
    agent_filter: Result<Document, ApplyError>,
    agent_created_at: &str,
    parent: &Sandbox,
    session: &mut ClientSession,
    render_sandbox: impl FnOnce(Document) -> Document,
) -> Result<(), ResourceWriteError> {
    let steps = resource_order((agent_filter, agent_created_at), (parent, render_sandbox));
    let update = || doc! { "$inc": { "agent_command_admission_fence": 1_i64 } };
    for step in steps {
        match step {
            ResourceFence::Agent((filter, created_at)) => {
                let mut filter = filter.map_err(ResourceWriteError::Agent)?;
                filter.insert("record.created_at", created_at);
                let result = agents
                    .update_one(filter, update())
                    .session(&mut *session)
                    .await
                    .map_err(|error| ResourceWriteError::Agent(error.into()))?;
                if !matched_resource(result.matched_count) {
                    return Err(ResourceWriteError::Agent(
                        CommandLedgerError::Conflict.into(),
                    ));
                }
            }
            ResourceFence::Sandbox((parent, render)) => {
                let revision = signed(parent.revision, "resource revision")
                    .map_err(|_| ResourceWriteError::SandboxRevision)?;
                let filter = render(doc! {
                    "_id": parent.id.as_str(),
                    "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                    "revision": revision,
                    "record.created_at": &parent.created_at,
                });
                let result = sandboxes
                    .update_one(filter, update())
                    .session(&mut *session)
                    .await
                    .map_err(|error| ResourceWriteError::Sandbox(error.into()))?;
                if !matched_resource(result.matched_count) {
                    return Err(ResourceWriteError::Sandbox(
                        CommandLedgerError::Conflict.into(),
                    ));
                }
            }
        }
    }
    Ok(())
}

#[doc(hidden)]
// formal: core — Distinguish absent, Int64 and malformed response fence fields. | BSON | Feed the retained signed value to the fence increment. | agent_commands::targeted_control_fences::rules::next_response_fence
pub fn advance_response_fence(row: &Document) -> Option<u64> {
    let field = match row.get("explicit_control_admission_fence") {
        None => ResponseFenceField::Absent,
        Some(Bson::Int64(value)) => ResponseFenceField::Integer(*value),
        _ => ResponseFenceField::Invalid,
    };
    next_response_fence(field)
}

// formal: core — Advance only a valid retained Int64 response fence and encode its exact command filter. | MongoDB BSON | Keep the signed revision and original typed dispatch mirror. | agent_commands::targeted_control_fences::rules::next_response_fence
pub fn response(
    response: &AdmittedAgentCommand,
    row: &Document,
) -> Result<(u64, Document), ApplyError> {
    let next = advance_response_fence(row).ok_or(CommandLedgerError::Corrupt)?;
    let revision =
        signed(response.revision, "response revision").map_err(|_| CommandLedgerError::Corrupt)?;
    let dispatch = record_bson(&response.work.dispatch).map_err(|_| CommandLedgerError::Corrupt)?;
    let filter = doc! {
        "_id": response.receipt.envelope.command_id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "revision": revision,
        "agent_id": response.receipt.envelope.agent_id.as_str(),
        "response_id": response.receipt.response_id.as_ref().map(|id| id.as_str()),
        "record.work.dispatch": dispatch,
    };
    Ok((next, filter))
}
