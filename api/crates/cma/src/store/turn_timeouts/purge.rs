//! Retired Sandbox purge eligibility for retained Agent turn timeout records.
use futures_util::TryStreamExt as _;
use layer2_core::SandboxId;
use mongodb::{
    bson::{doc, Bson, Document},
    ClientSession,
};

use crate::store::{agents::read_agent, sandbox_mongo::MongoSandboxStore};

pub(in crate::store) enum PurgeAgentsError {
    Conflict,
    Driver(mongodb::error::Error),
}

/// Inspect every Agent document matching either top-level `sandbox_id` or
/// `record.sandbox_id` within the purge transaction. Fail closed unless both
/// Sandbox IDs agree and every retained turn timeout is absent or a validated
/// `Terminal`/`Superseded` timeout bound to the same Agent incarnation.
pub(in crate::store) async fn load_purgeable_agents(
    store: &MongoSandboxStore,
    id: &SandboxId,
    session: &mut ClientSession,
) -> Result<Vec<Document>, PurgeAgentsError> {
    let mut cursor = store
        .agents
        .find(doc! {
            "$or": [
                { "sandbox_id": id.as_str() },
                { "record.sandbox_id": id.as_str() },
            ]
        })
        .batch_size(16)
        .session(&mut *session)
        .await
        .map_err(PurgeAgentsError::Driver)?;
    let documents = cursor
        .stream(&mut *session)
        .try_collect::<Vec<_>>()
        .await
        .map_err(PurgeAgentsError::Driver)?;
    for document in &documents {
        validate_agent_for_purge(document, id)?;
    }
    Ok(documents)
}

fn validate_agent_for_purge(document: &Document, id: &SandboxId) -> Result<(), PurgeAgentsError> {
    let top_sandbox_id = document
        .get_str("sandbox_id")
        .map_err(|_| PurgeAgentsError::Conflict)?;
    let record = document
        .get_document("record")
        .map_err(|_| PurgeAgentsError::Conflict)?;
    let record_sandbox_id = record
        .get_str("sandbox_id")
        .map_err(|_| PurgeAgentsError::Conflict)?;
    if top_sandbox_id != id.as_str() || record_sandbox_id != id.as_str() {
        return Err(PurgeAgentsError::Conflict);
    }
    let timeout = match record.get("conversation") {
        None => None,
        Some(Bson::Document(conversation)) => conversation.get("turn_timeout"),
        Some(_) => return Err(PurgeAgentsError::Conflict),
    };
    match timeout {
        None => Ok(()),
        Some(Bson::Null) => Err(PurgeAgentsError::Conflict),
        Some(_) => {
            let agent = read_agent(document).map_err(|_| PurgeAgentsError::Conflict)?;
            if agent.sandbox_id != *id
                || agent.conversation.turn_timeout.is_none()
                || agent.blocks_retired_sandbox_purge()
            {
                return Err(PurgeAgentsError::Conflict);
            }
            Ok(())
        }
    }
}
