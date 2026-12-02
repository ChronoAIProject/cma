//! Snapshot proof of a conversation receipt after an uncertain commit.

use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::AgentLogEntry;
use mongodb::bson::doc;
use mongodb::options::ReadConcern;

use crate::store::agent_commands::binding;
use crate::store::agent_log::scan_complete_log_with_snapshot_session;
use crate::store::agent_log_telemetry::ScanCaller;
use crate::store::agents::read_agent;
use crate::store::sandbox_mongo::MongoSandboxStore;

use super::reads::{snapshot_error, snapshot_session};
use super::ConversationReceipt;

#[cfg(test)]
pub(in crate::store) async fn reconcile_conversation(
    store: &MongoSandboxStore,
    receipt: &ConversationReceipt,
) -> Result<bool, SandboxStoreError> {
    let mut session = snapshot_session(store, None).await?;
    reconcile_conversation_snapshot(store, receipt, &mut session).await
}

pub(super) async fn reconcile_conversation_after_commit(
    store: &MongoSandboxStore,
    receipt: &ConversationReceipt,
    snapshot_time: mongodb::bson::Timestamp,
) -> Result<bool, SandboxStoreError> {
    let mut session = snapshot_session(store, Some(snapshot_time)).await?;
    reconcile_conversation_snapshot(store, receipt, &mut session).await
}

pub(in crate::store) async fn reconcile_conversation_snapshot(
    store: &MongoSandboxStore,
    receipt: &ConversationReceipt,
    session: &mut mongodb::ClientSession,
) -> Result<bool, SandboxStoreError> {
    let agent = store
        .agents
        .find_one(doc! { "_id": receipt.agent.id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(&mut *session)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .as_ref()
        .map(read_agent)
        .transpose()?;
    if receipt.segmented.is_none() && agent.as_ref() != Some(&receipt.agent) {
        return Ok(false);
    }
    if let Some(dispatch) = &receipt.command_dispatch {
        if !binding::matches_snapshot(store, dispatch, session).await? {
            return Ok(false);
        }
    }
    if let Some(recorded) = &receipt.segmented {
        if recorded.next != receipt.agent || recorded.logs != receipt.logs {
            return Ok(false);
        }
        return recorded.matches(store, session).await;
    }
    let Some(first_receipt_seq) = receipt.logs.first().map(|entry| entry.seq) else {
        return Ok(false);
    };
    let mut logs = Vec::with_capacity(receipt.logs.len());
    scan_complete_log_with_snapshot_session(
        ScanCaller::UnknownCommitProof,
        store,
        &receipt.agent.id,
        receipt.agent.conversation.last_seq,
        session,
        |entry| {
            if entry.seq >= first_receipt_seq {
                logs.push(entry);
            }
            Ok(())
        },
    )
    .await
    .map_err(|error| snapshot_error(error.into()))?;
    receipt_logs_match(&logs, receipt)
}

fn receipt_logs_match(
    logs: &[AgentLogEntry],
    receipt: &ConversationReceipt,
) -> Result<bool, SandboxStoreError> {
    if receipt.logs.last().map(|entry| entry.seq) != Some(receipt.agent.conversation.last_seq) {
        return Ok(false);
    }
    if logs.len() != receipt.logs.len() {
        return Ok(false);
    }
    for (actual, expected) in logs.iter().zip(&receipt.logs) {
        if actual.seq != expected.seq {
            return Ok(false);
        }
        if actual != expected {
            return Err(SandboxStoreError::SequenceConflict);
        }
    }
    Ok(true)
}
