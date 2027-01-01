//! Fence the retained Agent and Sandbox for queued cancellation or edit.

use cma_kit_mongo::signed;
use layer2_core::sandbox::{agent_io::CommandLedgerError, Agent, Sandbox};
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession, Collection,
};

use super::ApplyError;
use crate::DOCUMENT_SCHEMA_VERSION;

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
    let fence = || doc! { "$inc": { "agent_command_admission_fence": 1_i64 } };
    for (collection, id, revision, created_at, version_filter, update) in [
        (
            agents,
            agent.id.as_str(),
            agent.revision,
            &agent.created_at,
            Bson::Document(doc! { "$in": [1_i64, 2_i64] }),
            agent_update.unwrap_or_else(fence),
        ),
        (
            sandboxes,
            parent.id.as_str(),
            parent.revision,
            &parent.created_at,
            Bson::Int64(DOCUMENT_SCHEMA_VERSION),
            fence(),
        ),
    ] {
        let revision =
            signed(revision, "resource revision").map_err(|_| CommandLedgerError::Corrupt)?;
        let filter = render_filter(
            collection,
            doc! {
                "_id": id,
                "document_schema_version": version_filter,
                "revision": revision,
                "record.created_at": created_at,
            },
        );
        let changed = collection
            .update_one(filter, update)
            .session(&mut *session)
            .await?;
        if changed.matched_count != 1 {
            return Err(CommandLedgerError::Conflict.into());
        }
    }
    Ok(())
}
