//! Append one entry to a log without segments. The Agent row and the log row change in one
//! transaction. Preparing the fleet, telemetry and the task that reads an unknown commit back
//! belong to the application.
use cma_kit_mongo::transactions::{is_duplicate_key, is_transient};
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, Agent, AgentLogCheckpoint, AgentLogEntry, AgentLogKind},
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf, Timestamp},
    error::Error,
    ClientSession,
};
use std::slice::from_ref;

use super::{
    append_readback::reconcile_append,
    appended_event::{
        appended_event, carry_checkpoint, next_entry, rules::enqueues_suggestions,
        EnqueueSuggestions,
    },
    complete_scan::{complete, CompleteScanOptions, IntegrityFailurePolicy},
    legacy_append::{audit_checkpoint, prepare_append},
    legacy_proof::trusted_summary,
    summary::LogSummary,
    INTEGRITY_FIELD,
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_log_segments::{
        log_store::AgentLogs, read_observation::ReadPort, writer_plan::AppendCapacity,
        TransactionLogError,
    },
    agent_log_storage::scan_telemetry::ScanCaller,
    agent_stop_evidence::rules::required_value,
    lifecycle_transaction::publication_rules::{
        publication_write_failure, PublicationRow, PublicationWriteFailure,
    },
    sandbox_storage::{require_version, retirement_receipt::TRANSACTION_ATTEMPTS, signed},
    transaction_terminal::{
        publication::{commit_transaction, start_transaction},
        GuardedTerminal,
    },
    workspace_admission_retry::rules::admission_retry_detail,
    DOCUMENT_SCHEMA_VERSION,
};

#[doc(hidden)]
pub mod rules;
use rules::{absent_refusal, append_end, AbsentAgent, AppendEnd, Attempted};

/// How one append ended.
#[derive(Debug)]
pub enum Appended {
    Stored(AgentLogEntry),
    Unknown(UnknownAppend),
}

/// An entry whose commit has no answer. No other append starts before it is read back.
#[derive(Debug)]
pub struct UnknownAppend {
    pub entry: AgentLogEntry,
    /// The last time that the session of the append has seen.
    pub at: Timestamp,
    /// What the commit reported.
    pub error: String,
}

impl UnknownAppend {
    // formal: core — Read the entry in the snapshot of its own append, or keep the result unknown. | MongoDB driver | Without the entry the first error of the commit is reported. | agent_stop_evidence::rules::required_value
    pub async fn read_back<A: Sync, P: ReadPort>(
        &self,
        store: AgentLogs<'_, A, P>,
        caller: ScanCaller,
    ) -> Result<AgentLogEntry, SandboxStoreError> {
        let stored = reconcile_append(store, &self.entry, self.at, caller).await?;
        let unknown = format!("agent log commit remained unknown: {}", self.error);
        required_value(stored, unavailable(unknown))
    }
}

// formal: no decision — Report this text as an unavailable store.
fn unavailable(text: impl ToString) -> SandboxStoreError {
    SandboxStoreError::Unavailable(text.to_string())
}

/// Append one entry above the head that its own transaction reads.
// formal: core — Repeat an attempt only when it kept nothing. | MongoDB driver | The attempts are counted, and the last driver error is reported when they are used. | agent_log_storage::append::rules::append_end
pub async fn append<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    caller: ScanCaller,
    id: &AgentId,
    appended_at: &str,
    kind: &AgentLogKind,
    enqueue: EnqueueSuggestions<A>,
) -> Result<Appended, SandboxStoreError> {
    let mut last = None;
    for number in 0..TRANSACTION_ATTEMPTS {
        if number > 0 {
            tokio::task::yield_now().await;
        }
        let attempted = attempt(store, caller, id, appended_at, kind, enqueue).await;
        match append_end(attempted.unwrap_or_else(unsent), is_transient) {
            AppendEnd::Stored(entry) => return Ok(Appended::Stored(entry)),
            AppendEnd::Again(error) => last = Some(error.to_string()),
            AppendEnd::ReadBack(entry, at, error) => {
                let error = error.to_string();
                return Ok(Appended::Unknown(UnknownAppend { entry, at, error }));
            }
            AppendEnd::Untimed(error) => {
                return Err(unavailable(format!(
                    "agent log commit remained unknown without an operation time: {error}"
                )))
            }
            AppendEnd::Refuse(refusal) => return Err(refusal),
            AppendEnd::Unavailable(error) => return Err(unavailable(error)),
        }
    }
    Err(unavailable(format!(
        "agent log transaction exhausted its retry budget: {}",
        admission_retry_detail(last.as_deref())
    )))
}

type Attempt = Attempted<AgentLogEntry, Timestamp, SandboxStoreError, Error>;

#[doc(hidden)]
// formal: blocked — Tell a refusal from a driver error before the commit. | layer2_core SandboxStoreError and MongoDB driver error | Decided by rules::append_end from this view. | agent_log_append::an_attempt_without_a_commit_keeps_its_error
pub fn unsent(error: TransactionLogError) -> Attempt {
    match error {
        TransactionLogError::Domain(refusal) => Attempted::Refused(refusal),
        TransactionLogError::Driver(error) => Attempted::Failed(error),
    }
}

// formal: blocked — Write, abort a failed write, and commit every other one. | async MongoDB calls | rules::append_end decides what follows. | agent_log_append::an_append_repeats_only_what_kept_nothing
async fn attempt<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    caller: ScanCaller,
    id: &AgentId,
    appended_at: &str,
    kind: &AgentLogKind,
    enqueue: EnqueueSuggestions<A>,
) -> Result<Attempt, TransactionLogError> {
    let session = store.client.start_session().await;
    let mut session = session.map_err(TransactionLogError::Driver)?;
    start_transaction(&mut session)
        .await
        .map_err(TransactionLogError::Driver)?;
    let written =
        append_in_transaction(store, caller, &mut session, id, appended_at, kind, enqueue).await;
    let entry = match written {
        Ok(entry) => entry,
        Err(error) => {
            let _ = session.abort_guarded().await;
            return Err(error);
        }
    };
    let commit = commit_transaction(&mut session).await;
    Ok(Attempted::Sent(entry, commit, session.operation_time()))
}

/// Write one entry in the caller's transaction. The caller commits or aborts it.
// formal: core — Advance exactly the head that was read. | MongoDB driver and BSON | A sealed history is never matched. The Agent, its proof, the entry and the log row name their own rules. | agent_access_requests::worker_rules::exactly_one_match
pub async fn append_in_transaction<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    caller: ScanCaller,
    session: &mut ClientSession,
    id: &AgentId,
    appended_at: &str,
    kind: &AgentLogKind,
    enqueue: EnqueueSuggestions<A>,
) -> Result<AgentLogEntry, TransactionLogError> {
    let (row, agent) = stored_agent(store, session, id).await?;
    let (summary, semantic) = proved_log(store, caller, session, id, &agent, &row).await?;
    let entry = next_entry(&agent, id, appended_at, kind)?;
    let mut next = agent.clone();
    next.conversation.last_seq = entry.seq;
    let logs = from_ref(&entry);
    let semantic = semantic.after_append(logs, &next)?;
    let revision = agent.revision;
    let capacity = AppendCapacity::Normal;
    let append = prepare_append(&agent, &summary, logs, revision, semantic, capacity)?;
    let sequence = |seq| signed(seq, "agent log sequence").map_err(SandboxStoreError::Corrupt);
    let previous = sequence(agent.conversation.last_seq)?;
    let mut fields = doc! {
        "last_seq": sequence(entry.seq)?,
        "record.conversation.last_seq": sequence(entry.seq)?,
        INTEGRITY_FIELD: append.integrity,
    };
    carry_checkpoint(&entry, &row, &agent, &next, &mut fields)?;
    let head = doc! {
        "_id": id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "last_seq": previous,
        "record.conversation.last_seq": previous,
        "channel_history_seal": { "$exists": false },
    };
    let advanced = store
        .agents
        .update_one(head, doc! { "$set": fields })
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    if !exactly_one_match(advanced.matched_count) {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    store
        .agent_log
        .clone_with_type::<RawDocumentBuf>()
        .insert_one(&append.documents[0])
        .session(&mut *session)
        .await
        .map_err(log_write_error)?;
    queue_suggestions(store, session, id, &entry, enqueue).await?;
    Ok(entry)
}

// formal: core — Refuse an Agent row of another version as a conflict, and only an absent one as missing. | MongoDB driver and BSON | The second read runs only without a row of this version. | agent_log_storage::append::rules::absent_refusal
async fn stored_agent<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    session: &mut ClientSession,
    id: &AgentId,
) -> Result<(Document, Agent), TransactionLogError> {
    let agents = store.agents;
    let current = doc! {
        "_id": id.as_str(),
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
    };
    let row = agents.find_one(current).session(&mut *session).await;
    let Some(row) = row.map_err(TransactionLogError::Driver)? else {
        let stored = agents
            .find_one(doc! { "_id": id.as_str() })
            .projection(doc! { "_id": 1 })
            .session(session)
            .await
            .map_err(TransactionLogError::Driver)?;
        let answers = AbsentAgent {
            other_version: SandboxStoreError::SequenceConflict,
            missing: SandboxStoreError::NotFound,
        };
        return Err(absent_refusal(stored.is_some(), answers).into());
    };
    require_version(&row).map_err(SandboxStoreError::Corrupt)?;
    let agent = P::read_agent(&row)?;
    Ok((row, agent))
}

// formal: core — Use the stored proof of the log, or audit the complete log. | BSON and MongoDB driver | The scan quarantines a damaged log under the application's own accounting. A proof without a checkpoint is corrupt. | agent_log_storage::complete_scan::rules::quarantine_action
async fn proved_log<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    caller: ScanCaller,
    session: &mut ClientSession,
    id: &AgentId,
    agent: &Agent,
    row: &Document,
) -> Result<(LogSummary, AgentLogCheckpoint), TransactionLogError> {
    if let Some(summary) = trusted_summary(store, agent, row, caller, session, false).await? {
        let semantic = summary.semantic().cloned().ok_or_else(|| {
            SandboxStoreError::Corrupt(
                "trusted Agent log metadata has no semantic checkpoint".into(),
            )
        })?;
        return Ok((summary, semantic));
    }
    let mut entries = Vec::new();
    let options = CompleteScanOptions {
        snapshot: false,
        failure_policy: IntegrityFailurePolicy::Quarantine,
    };
    let last = agent.conversation.last_seq;
    let scan = complete(store, caller, id, last, session, options, |entry| {
        entries.push(entry);
        Ok(())
    });
    let summary = scan.await?;
    let semantic = audit_checkpoint(store, agent, &entries, session).await?;
    Ok((summary, semantic))
}

#[doc(hidden)]
// formal: core — Report a taken log position as a sequence conflict. | MongoDB driver | The driver names the duplicate key. | lifecycle_transaction::publication_rules::publication_write_failure
pub fn log_write_error(error: Error) -> TransactionLogError {
    match publication_write_failure(is_duplicate_key(&error), PublicationRow::Log) {
        PublicationWriteFailure::Driver => TransactionLogError::Driver(error),
        PublicationWriteFailure::Duplicate | PublicationWriteFailure::SequenceConflict => {
            SandboxStoreError::SequenceConflict.into()
        }
    }
}

// formal: core — Queue suggestions only for a completed turn. | MongoDB driver | The Agent is read again, with the head that this append gave it. | agent_log_storage::appended_event::rules::enqueues_suggestions
async fn queue_suggestions<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    session: &mut ClientSession,
    id: &AgentId,
    entry: &AgentLogEntry,
    enqueue: EnqueueSuggestions<A>,
) -> Result<(), TransactionLogError> {
    if !enqueues_suggestions(appended_event(&entry.kind)) {
        return Ok(());
    }
    let row = store
        .agents
        .find_one(doc! { "_id": id.as_str() })
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?
        .ok_or(SandboxStoreError::NotFound)?;
    let agent = P::read_agent(&row)?;
    enqueue(store.application, &agent, from_ref(entry), session).await
}
