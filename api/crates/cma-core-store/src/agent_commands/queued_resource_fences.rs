//! Fence the retained Agent and Sandbox for queued cancellation or edit.

use cma_kit_mongo::signed;
use layer2_core::sandbox::{agent_io::CommandLedgerError, Agent, Sandbox};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use super::ApplyError;
use crate::DOCUMENT_SCHEMA_VERSION;

#[doc(hidden)]
pub mod rules;

use rules::{fence_plan, matched_resource, Resource, RowKind, SchemaVersion};

// formal: core — Apply the Agent and Sandbox fences in order on the caller's session. | MongoDB BSON | Render each planned schema and reject an invalid revision, driver failure or non-single match at that step. | agent_commands::queued_resource_fences::rules::fence_plan
pub async fn resources(
    agents: &Collection<Document>,
    sandboxes: &Collection<Document>,
    agent: &Agent,
    parent: &Sandbox,
    agent_update: Option<Document>,
    session: &mut ClientSession,
    render_filter: impl Fn(&Collection<Document>, Document) -> Document,
) -> Result<(), ApplyError> {
    // Both supported Agent envelopes were decoded in this same transaction.
    // The Sandbox retains its own format; adoption must not disable cancellation.
    let steps = fence_plan(
        Resource {
            id: agent.id.as_str(),
            revision: agent.revision,
            created_at: &agent.created_at,
        },
        Resource {
            id: parent.id.as_str(),
            revision: parent.revision,
            created_at: &parent.created_at,
        },
        agent_update,
        DOCUMENT_SCHEMA_VERSION,
    );
    for step in steps {
        let collection = match step.row {
            RowKind::Agent => agents,
            RowKind::Sandbox => sandboxes,
        };
        let version = match step.schema {
            SchemaVersion::Either(versions) => Bson::Document(doc! { "$in": versions.to_vec() }),
            SchemaVersion::Exact(version) => Bson::Int64(version),
        };
        let update = step
            .prepared_update
            .unwrap_or_else(|| doc! { "$inc": { "agent_command_admission_fence": 1_i64 } });
        let revision = signed(step.resource.revision, "resource revision")
            .map_err(|_| CommandLedgerError::Corrupt)?;
        let filter = render_filter(
            collection,
            doc! {
                "_id": step.resource.id,
                "document_schema_version": version,
                "revision": revision,
                "record.created_at": step.resource.created_at,
            },
        );
        let changed = collection
            .update_one(filter, update)
            .session(&mut *session)
            .await?;
        if !matched_resource(changed.matched_count) {
            return Err(CommandLedgerError::Conflict.into());
        }
    }
    Ok(())
}
