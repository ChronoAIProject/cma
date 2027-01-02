//! A cache identity includes separately published evidence and quarantine.
use crate::{
    agent_log_reads::{snapshot_session, transaction_error},
    agent_log_segments::{
        log_store::AgentLogs, projection::stored, read_format, read_observation::ReadPort,
        reads::certified::read_head, writer_commit::rules::stored_exactly, TransactionLogError,
    },
    agent_log_storage::legacy_proof::rules::reads_legacy,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{bson::doc, options::ReadConcern};
use sha2::{Digest, Sha256};

/// Identify everything that the output of this unchanged Agent is read from.
// formal: core — Name a generation only for the unchanged Agent, and add the head and projection of a segmented log. | BSON, Serde, SHA-256 and MongoDB driver | Read all rows in one snapshot and digest their bytes in the original order. Also decided by agent_log_storage::legacy_proof::rules::reads_legacy. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn read<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
) -> Result<Option<Vec<u8>>, SandboxStoreError> {
    let mut session = snapshot_session(store).await?;
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .read_concern(ReadConcern::snapshot())
        .session(&mut session)
        .await
        .map_err(|error| transaction_error(TransactionLogError::Driver(error)))?
        .ok_or(SandboxStoreError::NotFound)?;
    let current = P::read_agent(&row)?;
    if !stored_exactly(Some(&current), agent, <Agent as PartialEq>::eq) {
        return Ok(None);
    }
    let mut digest = Sha256::new();
    digest.update(row.to_vec().map_err(unreadable)?);
    if !reads_legacy(read_format(&row)?.as_ref()) {
        // Reuse the current audit, head, seal-boundary and aggregate checks.
        // This reads bounded metadata, never folds the active source interval.
        let head = read_head(store, &row, &mut session, true)
            .await
            .map_err(transaction_error)?;
        let projection = stored::read(store, agent, &head, &mut session)
            .await
            .map_err(transaction_error)?;
        digest.update(serde_json::to_vec(&(head, projection)).map_err(unreadable)?);
    }
    Ok(Some(digest.finalize().to_vec()))
}

/// Identify the stored row of this unchanged Agent. The row includes its format, its source and
/// proof generations and its quarantine, so no cached result survives a change of them.
// formal: core — Name a generation only for the unchanged Agent. | BSON, SHA-256 and MongoDB driver | Digest the bytes of the row that was compared. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn read_source<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
) -> Result<Option<Vec<u8>>, SandboxStoreError> {
    let row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?
        .ok_or(SandboxStoreError::NotFound)?;
    let current = P::read_agent(&row)?;
    if !stored_exactly(Some(&current), agent, <Agent as PartialEq>::eq) {
        return Ok(None);
    }
    Ok(Some(
        Sha256::digest(row.to_vec().map_err(unreadable)?).to_vec(),
    ))
}

#[doc(hidden)]
// formal: blocked — Report a value that cannot be encoded as corrupt. | BSON and Serde error text | The library's text is kept. | agent_output_generation::an_unreadable_value_keeps_its_text
pub fn unreadable(error: impl std::fmt::Display) -> SandboxStoreError {
    SandboxStoreError::Corrupt(error.to_string())
}
