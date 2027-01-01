//! Read a published response's candidate under the caller's transaction.

use std::future::Future;

use layer2_core::{
    ids::AgentCommandId,
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandLedgerError},
        store::SandboxStoreError,
    },
    AgentId,
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::agent_log_codec::{log_id, read_entry};

use super::{records, ApplyError};

#[doc(hidden)]
pub mod rules;

use rules::{candidate_key, CandidateKey};

// formal: core — Read the turn origin, then the exact command in the same publication session. | MongoDB driver | Bind the selected command to the publication Agent and keep the original decode error mapping. | agent_commands::published_response::rules::candidate_key
pub async fn read(
    logs: &Collection<Document>,
    commands: &Collection<Document>,
    agent: &AgentId,
    turn: u64,
    session: &mut ClientSession,
    log_error: impl FnOnce(SandboxStoreError) -> CommandLedgerError,
) -> Result<Option<(Document, AdmittedAgentCommand)>, ApplyError> {
    let start_id = log_id(agent, turn);
    let row = read_with(
        session,
        agent.as_str(),
        |session| async {
            let start = logs
                .find_one(doc! { "_id": start_id })
                .session(&mut *session)
                .await?;
            Ok((session, start))
        },
        |row| Ok::<_, ApplyError>(read_entry(row).map_err(log_error)?.originating_command()),
        |session, key| async move {
            Ok(commands
                .find_one(doc! { "_id": key.origin.as_str(), "agent_id": key.agent })
                .session(session)
                .await?)
        },
    )
    .await?;
    row.map(|row| {
        let command = records::read(&row)?;
        Ok((row, command))
    })
    .transpose()
}

#[doc(hidden)]
// formal: core — Ask for the derived command key only after a successful start read. | MongoDB BSON | Preserve the original read result and the caller's unchanged session. | agent_commands::published_response::rules::candidate_key
pub async fn read_with<'a, Port, Error, Start, Source>(
    port: Port,
    agent: &'a str,
    read_start: impl FnOnce(Port) -> Start,
    decode: impl FnOnce(&Document) -> Result<Option<AgentCommandId>, Error>,
    read_source: impl FnOnce(Port, CandidateKey<'a, AgentCommandId>) -> Source,
) -> Result<Option<Document>, Error>
where
    Start: Future<Output = Result<(Port, Option<Document>), Error>>,
    Source: Future<Output = Result<Option<Document>, Error>>,
{
    let (port, start) = read_start(port).await?;
    let origin = start.as_ref().map(decode).transpose()?.flatten();
    let Some(key) = candidate_key(origin, agent) else {
        return Ok(None);
    };
    read_source(port, key).await
}
