//! Policy terminal publication shares the conversation writer transaction.
use cma_core_store::{
    agent_log_reader_rules::gate_write_matched,
    turn_timeout_publication::{
        competing_command_read, parent_write, receipt_document, receipt_matches,
        rules::{commit_action, confirm_commit, CommitAction, ConfirmationFailure},
    },
};
use layer2_core::sandbox::{store::SandboxStoreError, turn_timeout::TurnTimeoutSettlement};
use mongodb::bson::{doc, Document};

use super::{
    agent_commands::records,
    agent_conversation_store::ApplyError,
    agent_log_segments::{conversation::checkpoint, transaction_scope::TransactionScope},
    sandbox_mongo::{commit_transaction, signed, MongoSandboxStore},
    transaction_terminal::GuardedTerminal as _,
};

const RECEIPT: &str = "turn_policy_publication";
pub(crate) mod discovery;
pub(in crate::store) mod floor;
pub(in crate::store) mod purge;

// formal: core — Apply the guarded commit result and confirm an unknown outcome through the original receipt read. | cma_core_store::turn_timeout_publication::rules::commit_action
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

// formal: core — Keep the exact command check and use the qualified parent and competing-command selectors in the same session. | cma_core_store::turn_timeout_publication::parent_write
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
        || command.contains_key(RECEIPT)
        || command.contains_key("channel_history_seal")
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
    let updated = scope.update_one(&store.agent_commands, doc! {
        "_id":id.as_str(), "revision":signed(settled.revision,"turn policy command revision").map_err(|_| conflict())?, RECEIPT:{"$exists":false}
    }, doc! {"$set":{RECEIPT:receipt}}).await.map_err(ApplyError::Driver)?;
    if !gate_write_matched(updated.matched_count) {
        return Err(conflict());
    }
    Ok(())
}

// formal: core — Project the original checkpoint, Agent and optional dispatch sequence into the retained receipt. | cma_core_store::turn_timeout_publication::receipt_document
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

// formal: core — Read the retained receipt before decoding and checking the original command status. | cma_core_store::turn_timeout_publication::receipt_matches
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
    let Some(actual) = row.get(RECEIPT) else {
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
