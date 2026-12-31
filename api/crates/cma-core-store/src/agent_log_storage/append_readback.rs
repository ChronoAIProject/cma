//! Snapshot reads that settle an append or find the latest turn from the original log.
use super::{
    complete_scan::IntegrityFailurePolicy,
    legacy_proof::{trusted_summary, LegacyProofStore, LogVisit},
    summary::LogSummary,
};
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_reads::transaction_error,
    agent_log_segments::{
        event_views::turn_start,
        read_observation::{ReadObservation, ReadPort},
        writer_commit::rules::stored_exactly,
        TransactionLogError,
    },
};
use futures_util::future::BoxFuture;
use layer2_core::{
    sandbox::{store::SandboxStoreError, Agent, AgentLogCheckpoint, AgentLogEntry},
    AgentId,
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf, Timestamp},
    options::ReadConcern,
    ClientSession,
};

#[doc(hidden)]
pub mod rules;
use rules::{append_is_stored, append_step, turn_start_valid, AppendStep};

/// The application's complete scans.
pub trait CompleteLogReader: LegacyProofStore {
    /// The complete scan of a snapshot. It quarantines a damaged log.
    fn scan_complete<'a>(
        &'a self,
        caller: Self::Caller,
        agent_id: &'a AgentId,
        through: u64,
        session: &'a mut ClientSession,
        visit: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>>;

    /// The complete scan on a session without a snapshot. The caller names what a damaged log leads to.
    fn scan_in_transaction<'a>(
        &'a self,
        caller: Self::Caller,
        agent_id: &'a AgentId,
        through: u64,
        session: &'a mut ClientSession,
        failure_policy: IntegrityFailurePolicy,
        visit: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>>;
}

// formal: no decision — Report a driver error as unavailable with its original text.
fn driver(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: no decision — Read one Agent row in the caller's snapshot.
async fn agent_row<S: LegacyProofStore>(
    store: &S,
    id: &AgentId,
    session: &mut ClientSession,
) -> Result<Option<Document>, SandboxStoreError> {
    store
        .agents()
        .find_one(doc! { "_id": id.as_str() })
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(driver)
}

// formal: core — Keep the latest turn whose start stands at its own position. | Agent log entry | Report another position as a sequence conflict. | agent_log_storage::append_readback::rules::turn_start_valid
fn note_turn(latest: &mut Option<u64>, entry: &AgentLogEntry) -> Result<(), SandboxStoreError> {
    if let Some(start) = turn_start(entry) {
        if !turn_start_valid(start.sequence, entry.seq) {
            return Err(SandboxStoreError::SequenceConflict);
        }
        *latest = Some(start.sequence);
    }
    Ok(())
}

/// The linear-message preflight shares the transactional dispatch proof.
// formal: core — Find the latest turn of exactly the expected Agent. | Agent and MongoDB driver | Use the trusted checkpoint when there is one, else scan the whole log in the same snapshot. The checkpoint and each row name their own rules. | agent_log_segments::writer_commit::rules::stored_exactly
pub async fn latest_turn<S: CompleteLogReader>(
    store: &S,
    expected: &Agent,
    caller: S::Caller,
) -> Result<Option<u64>, SandboxStoreError> {
    let mut session = store
        .client()
        .start_session()
        .snapshot(true)
        .await
        .map_err(driver)?;
    let row = agent_row(store, &expected.id, &mut session)
        .await?
        .ok_or(SandboxStoreError::NotFound)?;
    let agent = S::Reads::read_agent(&row)?;
    if !stored_exactly(Some(&agent), expected, <Agent as PartialEq>::eq) {
        return Err(SandboxStoreError::Conflict);
    }
    let proven = trusted_summary(store, &agent, &row, caller, &mut session, true)
        .await
        .map_err(transaction_error)?;
    if let Some(summary) = proven {
        return Ok(summary.semantic().and_then(AgentLogCheckpoint::latest_turn));
    }
    let mut latest = None;
    let mut visit = |entry: AgentLogEntry| note_turn(&mut latest, &entry);
    let through = agent.conversation.last_seq;
    store
        .scan_complete(caller, &agent.id, through, &mut session, &mut visit)
        .await
        .map_err(transaction_error)?;
    Ok(latest)
}

// formal: core — Keep the stored row only when it is exactly the appended entry. | Agent log entry | Pass other positions and report a changed entry as a sequence conflict. | agent_log_storage::append_readback::rules::append_step
fn find_append(
    found: &mut Option<AgentLogEntry>,
    entry: AgentLogEntry,
    expected: &AgentLogEntry,
) -> Result<(), SandboxStoreError> {
    match append_step(
        (entry.seq, expected.seq),
        (&entry, expected),
        <AgentLogEntry as PartialEq>::eq,
    ) {
        AppendStep::Other => {}
        AppendStep::Found => *found = Some(entry),
        AppendStep::Changed => return Err(SandboxStoreError::SequenceConflict),
    }
    Ok(())
}

/// Exact single-row reconciliation in the pinned commit snapshot.
// formal: core — Recognize an append only when the Agent has reached its position. | BSON and MongoDB driver | Read the Agent and its proof at the pinned time, then the single row or the whole log. The row names its own rule. | agent_log_storage::append_readback::rules::append_is_stored
pub async fn reconcile_append<S: CompleteLogReader>(
    store: &S,
    expected: &AgentLogEntry,
    at: Timestamp,
    caller: S::Caller,
) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
    let mut session = store
        .client()
        .start_session()
        .snapshot(true)
        .snapshot_time(at)
        .await
        .map_err(driver)?;
    let Some(row) = agent_row(store, &expected.agent_id, &mut session).await? else {
        return Ok(None);
    };
    let agent = S::Reads::read_agent(&row)?;
    let last = agent.conversation.last_seq;
    if !append_is_stored(last, expected.seq) {
        return Ok(None);
    }
    let proven = trusted_summary(store, &agent, &row, caller, &mut session, true)
        .await
        .map_err(transaction_error)?;
    if proven.is_some() {
        return exact_row(store, expected, &mut session).await;
    }
    let mut found = None;
    let mut visit = |entry: AgentLogEntry| find_append(&mut found, entry, expected);
    store
        .scan_complete(caller, &expected.agent_id, last, &mut session, &mut visit)
        .await
        .map_err(transaction_error)?;
    Ok(found)
}

// formal: core — Accept the row at the expected key only as exactly the expected entry. | BSON and MongoDB driver | Count the raw row, decode it and compare the whole entry. | agent_log_segments::writer_commit::rules::stored_exactly
async fn exact_row<S: LegacyProofStore>(
    store: &S,
    expected: &AgentLogEntry,
    session: &mut ClientSession,
) -> Result<Option<AgentLogEntry>, SandboxStoreError> {
    let mut observation = S::Reads::find(store.agent_log().name());
    let raw = store
        .agent_log()
        .clone_with_type::<RawDocumentBuf>()
        .find_one(doc! { "_id": log_id(&expected.agent_id, expected.seq) })
        .read_concern(ReadConcern::snapshot())
        .session(session)
        .await
        .map_err(driver)?;
    if let Some(raw) = &raw {
        observation.document(raw.as_bytes().len());
    }
    let Some(raw) = raw else {
        observation.complete();
        return Ok(None);
    };
    let document =
        Document::try_from(&raw).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let entry = read_entry(&document)?;
    observation.complete();
    if !stored_exactly(Some(&entry), expected, <AgentLogEntry as PartialEq>::eq) {
        return Err(SandboxStoreError::SequenceConflict);
    }
    Ok(Some(entry))
}
