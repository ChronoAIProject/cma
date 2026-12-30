//! Bounded observation of a retained command after an uncertain settlement.

use std::time::Duration;

use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandLedgerError};
use mongodb::{
    bson::{doc, Document, Timestamp},
    options::{ReadConcern, ReadPreference},
    Client, Collection,
};

pub mod rules;

use rules::{CausalSession, PrimaryMajorityRead};

pub const READBACK_BUDGET: Duration = Duration::from_secs(2);

// formal: core — Read one majority-confirmed row and apply the exact settlement evidence check. | command_settlement_readback::rules::settled_readback_matches
pub async fn read(
    client: &Client,
    commands: &Collection<Document>,
    expected: &AdmittedAgentCommand,
    operation_time: Option<Timestamp>,
    schema_version: i64,
) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
    let row = fetch_in_order(
        expected.receipt.envelope.command_id.as_str(),
        async |CausalSession| client.start_session().causal_consistency(true).await,
        async |mut session, PrimaryMajorityRead { command_id }| {
            if let Some(at) = operation_time {
                session.advance_operation_time(at);
            }
            commands
                .find_one(doc! { "_id": command_id })
                .read_concern(ReadConcern::majority())
                .selection_criteria(ReadPreference::Primary.into())
                .max_time(READBACK_BUDGET)
                .session(&mut session)
                .await
        },
    )
    .await
    .map_err(|_| CommandLedgerError::Unavailable)?;
    let command = row
        .as_ref()
        .map(|row| crate::command_records::read(row, schema_version))
        .transpose()?;
    Ok(command.filter(|command| {
        rules::settled_readback_matches(
            command.status.is_terminal(),
            command.revision,
            expected.revision,
            command.receipt == expected.receipt,
            command.work.dispatch == expected.work.dispatch,
        )
    }))
}

// formal: core — Open the causal session before the single command read. | command_settlement_readback::rules::readback_order
pub async fn fetch_in_order<'a, S, E>(
    command_id: &'a str,
    start: impl AsyncFnOnce(CausalSession) -> Result<S, E>,
    fetch: impl AsyncFnOnce(S, PrimaryMajorityRead<'a>) -> Result<Option<Document>, E>,
) -> Result<Option<Document>, E> {
    let (begin, query) = rules::readback_order(command_id);
    let session = start(begin).await?;
    fetch(session, query).await
}
