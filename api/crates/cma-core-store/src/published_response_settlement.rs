//! Find the command that started a published turn within the caller's transaction.

use std::future::Future;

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
        |session| async move {
            let row = logs
                .find_one(doc! {"_id": start_id})
                .session(&mut *session)
                .await
                .map_err(E::from)?;
            Ok((session, row))
        },
        origin,
        |session, id| async move {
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
pub async fn read_with<P, E, Start, Source>(
    port: P,
    read_start: impl FnOnce(P) -> Start,
    decode: impl FnOnce(&Document) -> Result<Option<AgentCommandId>, E>,
    read_source: impl FnOnce(P, AgentCommandId) -> Source,
) -> Result<Option<Document>, E>
where
    Start: Future<Output = Result<(P, Option<Document>), E>>,
    Source: Future<Output = Result<Option<Document>, E>>,
{
    let (port, row) = read_start(port).await?;
    let origin = row.as_ref().map(decode).transpose()?.flatten();
    let Followup::Read(id) = followup::<_, ()>(Evidence::TurnStart(origin)) else {
        return Ok(None);
    };
    read_source(port, id).await
}
