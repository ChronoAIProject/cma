//! Lend the Trigger binding, the owner fence and the commands to the shared terminal evidence.
use layer2_core::sandbox::agent_io::TriggerFirstMessagePolicy as _;
use super::conversation::applied;
use crate::store::{
    agent_log_integrity::TransactionLogError,
    sandbox_mongo::{wait_for_reconciliation, MongoSandboxStore},
    trigger_first_messages,
};
use cma_core_store::agent_log_segments::{
    terminal::{self as shared, FirstMessageWork, TerminalProof},
    transaction_scope::TransactionScope,
};
use layer2_core::sandbox::agent_io::{AdmittedAgentCommand, CommandLedgerError};
use mongodb::bson::Timestamp;

pub(in crate::store) use shared::Receipt;

// formal: no decision — Bind the Trigger binding and the owner fence to the end of a first message.
pub(in crate::store) async fn project(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    at: &str,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<Receipt>, TransactionLogError> {
    let work = FirstMessageWork {
        unsegmented: |store, command, session| {
            Box::pin(trigger_first_messages::project_terminal(
                store, command, session,
            ))
        },
        binding: |store, agent, session| {
            Box::pin(trigger_first_messages::require_receipt(
                store, agent, session,
            ))
        },
        fence_owner: |store, agent, session| {
            Box::pin(async move {
                store
                    .fence_agent_effect_transaction(agent, session)
                    .await
                    .map_err(applied)
            })
        },
    };
    shared::project(store.logs(), command, at, scope, &work).await
}

// formal: no decision — Bind the commands and the Trigger binding to the proof of an uncertain commit.
pub(in crate::store) async fn reconcile(
    store: &MongoSandboxStore,
    receipt: Option<&Receipt>,
    at: Option<Timestamp>,
) -> Result<bool, CommandLedgerError> {
    let proof = TerminalProof {
        commands: store.agent_commands.clone(),
        binding: |store, agent, session| {
            Box::pin(trigger_first_messages::require_command_receipt_snapshot(
                store, agent, session,
            ))
        },
        settle: |proof| Box::pin(wait_for_reconciliation("segmented Trigger terminal", proof)),
    };
    shared::reconcile(store, MongoSandboxStore::logs, receipt, at, proof).await
}
