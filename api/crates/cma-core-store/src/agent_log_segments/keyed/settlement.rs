//! Settle the original attempted transaction without reconstructing its result.
use super::{
    driver,
    rules::{settle, Settlement},
    Attempt,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::read_observation::ReadPort;
use crate::agent_log_segments::{
    publication::{self, Publication, PublicationIdentity},
    writer_readback,
    writer_reconcile::Outcome,
};
use layer2_core::sandbox::{store::SandboxStoreError, AgentLogEntry};
use mongodb::bson::Timestamp;

// formal: core — Acknowledge an unknown commit only by its own recorded publication. | MongoDB driver | Read the original result in one snapshot at the time of the attempt. | agent_log_segments::keyed::rules::settle
pub async fn after_unknown<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    operation: &PublicationIdentity,
    entry: &AgentLogEntry,
    attempted: &Attempt,
    snapshot_time: Option<Timestamp>,
) -> Result<AgentLogEntry, SandboxStoreError> {
    let at = snapshot_time.ok_or_else(unresolved)?;
    let mut snapshot = store
        .client
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map_err(driver)?;
    // Persist and suggestion-domain writes used the same transaction. The exact
    // immutable publication is evidence of that transaction, not just of a log
    // entry with the same kind observed against a different current head.
    let outcome = writer_readback::reconcile(
        store,
        operation,
        &attempted.next,
        std::slice::from_ref(entry),
        &publication::result_digest(entry)?,
        &mut snapshot,
    )
    .await?;
    match settle(
        recorded(&outcome),
        &attempted.publication,
        <Publication as PartialEq>::eq,
    ) {
        Settlement::Settled => Ok(entry.clone()),
        Settlement::Changed => Err(SandboxStoreError::Conflict),
        Settlement::Unresolved => Err(unresolved()),
    }
}

#[doc(hidden)]
// formal: blocked — Name the publication of a recorded result. | Publication of Layer 2 types | Decided by settle from this view. | agent_log_keyed_append::only_the_attempted_publication_settles
pub fn recorded(outcome: &Outcome) -> Option<&Publication> {
    match outcome {
        Outcome::Recorded(publication) => Some(publication),
        Outcome::Unknown => None,
    }
}

// formal: no decision — Construct the original unresolved-publication error.
fn unresolved() -> SandboxStoreError {
    SandboxStoreError::Unavailable(
        "keyed Agent log publication remains unknown; retain its original identity".into(),
    )
}
