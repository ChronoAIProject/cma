//! Policy terminal publication shares the conversation writer transaction.
use cma_core_store::{
    agent_log_reader_rules::gate_write_matched,
    turn_timeout_publication::{
        command_row_open, competing_command_read, parent_write, receipt_document, receipt_matches,
        receipt_update,
        rules::{commit_action, confirm_commit, CommitAction, ConfirmationFailure},
        RECEIPT_FIELD,
    },
};
use layer2_core::sandbox::{store::SandboxStoreError, turn_timeout::TurnTimeoutSettlement};
use mongodb::bson::{doc, Document};

use super::{
    agent_commands::records,
    agent_conversation_store::ApplyError,
    agent_log_segments::{conversation::checkpoint, transaction_scope::TransactionScope},
    sandbox_mongo::{commit_transaction, MongoSandboxStore},
    transaction_terminal::GuardedTerminal as _,
};

pub(crate) mod discovery;
pub(in crate::store) mod floor;
pub(in crate::store) mod purge;

// formal: blocked — Apply the guarded commit result and confirm an unknown outcome through the original receipt read. | MongoDB driver | Core Store proves commit_action. This function owns the transaction and reads the receipt again after an unknown commit. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::turn_timeout_tests::turn_policy_uncertain_commit_reconciles_without_repeating_the_terminal
pub(crate) async fn settle(
    store: &MongoSandboxStore,
    proof: &TurnTimeoutSettlement,
) -> Result<(), SandboxStoreError> {
    if confirmed(store, proof).await? {
        return Ok(());
    }
    let _writer = store.agent_writes.lock(&proof.snapshot().agent.id).await;
    let _platform = store.conversation_platform_guard(proof.mutation()).await;
    let mut session = store.client.start_session().await.map_err(unavailable)?;
    let mut scope = TransactionScope::start(&mut session)
        .await
        .map_err(unavailable)?;
    let applied = Box::pin(apply(store, proof, &mut scope)).await;
    let session = scope.release();
    if let Err(error) = applied {
        if let Err(abort) = session.abort_guarded().await {
            tracing::warn!(%abort, "turn policy transaction abort unconfirmed");
        }
        return Err(match error {
            ApplyError::Domain(error) => error,
            ApplyError::Driver(error) => unavailable(error),
        });
    }
    match commit_action(commit_transaction(session).await) {
        CommitAction::Published => {
            crate::telemetry::work::published(&proof.checkpoint().outcome.appended, "committed");
            Ok(())
        }
        CommitAction::CheckReceipt => {
            // A majority receipt can prove the action committed. Absence never
            // proves abortion; leave the same action for the next reconciliation.
            confirm_commit(confirmed(store, proof).await).map_err(|failure| match failure {
                ConfirmationFailure::Unconfirmed(message) => unavailable(message),
                ConfirmationFailure::Read(error) => error,
            })
        }
        CommitAction::Conflict => Err(SandboxStoreError::Conflict),
        CommitAction::Failed(error) => Err(unavailable(error)),
    }
}

// formal: blocked — Keep the exact command check and use the qualified parent and competing-command selectors in the same session. | MongoDB driver | Core Store builds the parent write and the competing-command selector. This function sends them in one session and compares the matched counts. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::turn_timeout_tests::turn_policy_terminal_loses_to_a_committed_result
async fn apply(
    store: &MongoSandboxStore,
    proof: &TurnTimeoutSettlement,
    scope: &mut TransactionScope<'_>,
) -> Result<(), ApplyError> {
    let conflict = || ApplyError::Domain(SandboxStoreError::Conflict);
    let current = &proof.snapshot().agent;
    let id = &proof.command().receipt.envelope.command_id;
    let command = scope
        .find_one(&store.agent_commands, doc! {"_id":id.as_str()})
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    if records::read(&command).map_err(|_| conflict())? != *proof.command()
        || !command_row_open(&command)
    {
        return Err(conflict());
    }
    let parent_row = scope
        .find_one(&store.sandboxes, doc! {"_id":current.sandbox_id.as_str()})
        .await
        .map_err(ApplyError::Driver)?
        .ok_or_else(conflict)?;
    let parent = super::sandboxes::read_sandbox(&parent_row).map_err(ApplyError::Domain)?;
    let (parent_filter, parent_update) = parent_write(
        parent.id.as_str(),
        parent.revision,
        current.owner.as_str(),
        parent.owner.as_str(),
        parent.status,
    )
    .ok_or_else(conflict)?;
    let locked = scope
        .update_one(&store.sandboxes, parent_filter, parent_update)
        .await
        .map_err(ApplyError::Driver)?;
    if !gate_write_matched(locked.matched_count) {
        return Err(conflict());
    }
    let (competing_filter, projection) = competing_command_read(current.id.as_str(), id.as_str());
    if scope
        .find_projected(&store.agent_commands, competing_filter, projection)
        .await
        .map_err(ApplyError::Driver)?
        .is_some()
    {
        return Err(conflict());
    }
    let settled = Box::pin(checkpoint::apply_turn_policy(store, proof, scope)).await?;
    let receipt = receipt(proof).map_err(ApplyError::Domain)?;
    let (filter, update) =
        receipt_update(id.as_str(), settled.revision, receipt).ok_or_else(conflict)?;
    let updated = scope
        .update_one(&store.agent_commands, filter, update)
        .await
        .map_err(ApplyError::Driver)?;
    if !gate_write_matched(updated.matched_count) {
        return Err(conflict());
    }
    Ok(())
}

// formal: blocked — Project the original checkpoint, Agent and optional dispatch sequence into the retained receipt. | cross-crate call | Core Store builds the receipt document. This function passes it the checkpoint, the Agent and the dispatch sequence of the proof. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::turn_timeout_tests::turn_policy_terminal_is_atomic_and_replays_after_restart
fn receipt(proof: &TurnTimeoutSettlement) -> Result<Document, SandboxStoreError> {
    receipt_document(
        &proof.checkpoint().update_id,
        &proof.checkpoint().update_fingerprint,
        proof.snapshot().agent.id.as_str(),
        proof
            .command()
            .work
            .dispatch
            .as_ref()
            .map(|dispatch| dispatch.turn_sequence),
    )
}

// formal: blocked — Read the retained receipt before decoding and checking the original command status. | MongoDB driver | Core Store proves receipt_matches. This function reads the command row and compares its status after the receipt. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::turn_timeout_tests::turn_policy_terminal_is_atomic_and_replays_after_restart
async fn confirmed(
    store: &MongoSandboxStore,
    proof: &TurnTimeoutSettlement,
) -> Result<bool, SandboxStoreError> {
    let Some(row) = store
        .agent_commands
        .find_one(doc! {"_id":proof.command().receipt.envelope.command_id.as_str()})
        .max_time(std::time::Duration::from_secs(1))
        .await
        .map_err(unavailable)?
    else {
        return Ok(false);
    };
    let Some(actual) = row.get(RECEIPT_FIELD) else {
        return Ok(false);
    };
    if !receipt_matches(actual, &receipt(proof)?)
        || records::read(&row)
            .map_err(|_| SandboxStoreError::Conflict)?
            .status
            != layer2_core::sandbox::agent_io::AgentResponseStatus::Failed
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(true)
}

fn unavailable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
