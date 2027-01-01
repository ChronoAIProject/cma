//! Validate the indexed log tip without loading its event payload.
use super::{
    inactivity_tip, invalid,
    projection::scalar_integer,
    rules::{metadata_schema_matches, tip_matches},
    sequence,
};
use crate::agent_log_segments::TransactionLogError;
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::{bson::Document, ClientSession, Collection};

// formal: core — Read the latest indexed metadata on the caller's collection and session. | MongoDB driver | Run the original indexed tip query and validate its row against the requested head. | agent_log_storage::inactivity::rules::tip_matches
pub async fn require_tip(
    logs: &Collection<Document>,
    agent_id: &str,
    head: u64,
    session: &mut ClientSession,
) -> Result<(), TransactionLogError> {
    let tip = inactivity_tip(logs, agent_id)
        .session(session)
        .await
        .map_err(TransactionLogError::Driver)?;
    validate(tip.as_ref(), head).map_err(Into::into)
}

// formal: core — Qualify the stored BSON version before comparing its sequence with the requested head. | MongoDB BSON | Refuse an absent tip and an unsupported envelope before the sequence comparison. | agent_log_storage::inactivity::rules::tip_matches
pub fn validate(tip: Option<&Document>, head: u64) -> Result<(), SandboxStoreError> {
    let tip = tip.ok_or_else(invalid)?;
    // The indexed tip can determine a proof result before the body is read.
    if !metadata_schema_matches(scalar_integer(tip, "document_schema_version")) {
        return Err(invalid());
    }
    if !tip_matches(sequence(tip), head) {
        return Err(invalid());
    }
    Ok(())
}
