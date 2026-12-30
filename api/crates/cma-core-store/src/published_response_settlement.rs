//! Find the command that started a published turn within the caller's transaction.

use layer2_core::ids::AgentCommandId;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

pub mod rules;

use rules::{followup, Evidence, Followup};

// formal: core — Read the start row first and only then read its originating command for the same Agent. | published_response_settlement::rules::followup
pub async fn read_candidate<E: From<mongodb::error::Error>>(
    logs: &Collection<Document>,
    commands: &Collection<Document>,
    agent: &str,
    start_id: &str,
    session: &mut ClientSession,
    origin: impl FnOnce(&Document) -> Result<Option<AgentCommandId>, E>,
) -> Result<Option<Document>, E> {
    read_with(
        session,
        async |session| {
            logs.find_one(doc! {"_id": start_id})
                .session(session)
                .await
                .map_err(E::from)
        },
        origin,
        async |session, id| {
            commands
                .find_one(doc! {"_id": id.as_str(), "agent_id": agent})
                .session(session)
                .await
                .map_err(E::from)
        },
    )
    .await
}

// formal: core — Drive the same start-before-source order through a recording or Mongo port. | published_response_settlement::rules::followup
pub async fn read_with<P, E>(
    port: &mut P,
    read_start: impl AsyncFnOnce(&mut P) -> Result<Option<Document>, E>,
    decode: impl FnOnce(&Document) -> Result<Option<AgentCommandId>, E>,
    read_source: impl AsyncFnOnce(&mut P, AgentCommandId) -> Result<Option<Document>, E>,
) -> Result<Option<Document>, E> {
    let origin = read_start(port)
        .await?
        .as_ref()
        .map(decode)
        .transpose()?
        .flatten();
    let Followup::Read(id) = followup::<_, ()>(Evidence::TurnStart(origin)) else {
        return Ok(None);
    };
    read_source(port, id).await
}
