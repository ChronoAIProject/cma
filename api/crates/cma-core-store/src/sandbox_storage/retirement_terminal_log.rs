//! The last rows of a legacy Agent log, written inside the retirement of its Sandbox.

use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogCheckpoint, AgentLogEntry};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession, Collection,
};

use super::agent_records::agent_replacement_fields;
use crate::agent_log_segments::{
    read_format, read_observation::ReadPort, writer_plan::AppendCapacity, TransactionLogError,
};
use crate::agent_log_storage::{
    complete_scan::{complete, CompleteLogAudit, CompleteScanOptions, IntegrityFailurePolicy},
    legacy_append::{prepare_append, PreparedAppend},
    legacy_proof::rules::reads_legacy,
    semantic_audit::audit_observed,
    summary::LogSummary,
    INTEGRITY_FIELD,
};
use crate::guarded::{preempt_with_fence, GuardedWriteError};
use crate::sandbox_transactions::ApplyError;

pub mod rules;
use rules::{retired_row_fence, terminal_history, TerminalHistory};

/// A legacy Agent as it was read, as it ends, and the rows between the two.
#[derive(Clone, Copy)]
pub struct LegacyAgentEnd<'a> {
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry],
}

/// Close one Agent and append its last rows. Returns the new fence and the last position.
// formal: blocked — Prepare the whole append, then fence and close the Agent row, then store the rows. | MongoDB driver and BSON | The caller's transaction owns every write. The history, the fence and the append are decided by the called rules. | retirement_terminal_log::a_trusted_log_closes_its_agent_and_appends_its_last_rows
pub async fn publish_legacy_agent_retirement<P: ReadPort>(
    port: &impl CompleteLogAudit,
    session: &mut ClientSession,
    row: &Document,
    end: LegacyAgentEnd<'_>,
    lease: &Document,
) -> Result<(u64, u64), ApplyError> {
    let prepared = prepare_legacy_terminal_log::<P>(port, session, row, end).await?;
    let change = doc! { "$set": terminal_agent_fields(end.next, prepared.integrity)? };
    let id = end.current.id.as_str();
    let fence = preempt_retired_row(port.agents(), session, id, lease, change).await?;
    port.source()
        .clone_with_type::<RawDocumentBuf>()
        .insert_many(prepared.documents)
        .ordered(true)
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    Ok((fence, end.next.conversation.last_seq))
}

/// Encode the last rows of a legacy Agent and the proof that follows them. Writes nothing to the retirement.
// formal: core — Refuse a segmented row before any read, and append only after the whole history is known. | BSON, MongoDB driver and Layer 2 checkpoints | The append has the room that is kept for a deletion. | agent_log_storage::legacy_proof::rules::reads_legacy
pub async fn prepare_legacy_terminal_log<P: ReadPort>(
    port: &impl CompleteLogAudit,
    session: &mut ClientSession,
    row: &Document,
    end: LegacyAgentEnd<'_>,
) -> Result<PreparedAppend, ApplyError> {
    if !reads_legacy(read_format(row).map_err(ApplyError::Domain)?.as_ref()) {
        return Err(corrupt(
            "retirement requires the segmented terminal writer".into(),
        ));
    }
    let LegacyAgentEnd {
        current,
        next,
        logs,
    } = end;
    let (summary, checkpoint) = closing_history::<P>(port, session, row, current).await?;
    let checkpoint = checkpoint
        .after_append(logs, next)
        .map_err(ApplyError::Domain)?;
    prepare_append(
        current,
        &summary,
        logs,
        next.revision,
        checkpoint,
        AppendCapacity::Delete,
    )
    .map_err(ApplyError::Domain)
}

// formal: core — Start from the trusted checkpoint, or read and audit the whole log. | MongoDB driver and Layer 2 checkpoints | A damaged log ends the transaction and is quarantined by the scan. The audit gets every row of the scan. | sandbox_storage::retirement_terminal_log::rules::terminal_history
async fn closing_history<P: ReadPort>(
    port: &impl CompleteLogAudit,
    session: &mut ClientSession,
    row: &Document,
    current: &Agent,
) -> Result<(LogSummary, AgentLogCheckpoint), ApplyError> {
    let trusted = port.trusted_summary(current, row, &mut *session).await;
    let trusted = trusted.map_err(log_error)?.map(|summary| {
        let checkpoint = summary.semantic().cloned();
        (summary, checkpoint)
    });
    match terminal_history(trusted) {
        TerminalHistory::Trusted(summary, checkpoint) => Ok((summary, checkpoint)),
        TerminalHistory::WithoutCheckpoint => {
            Err(corrupt("terminal log has no semantic checkpoint".into()))
        }
        TerminalHistory::Unproved => {
            let (id, head) = (&current.id, current.conversation.last_seq);
            let options = CompleteScanOptions {
                snapshot: false,
                failure_policy: IntegrityFailurePolicy::Quarantine,
            };
            let mut retained = Vec::new();
            let summary = complete::<P, _>(port, id, head, session, options, |entry| {
                retained.push(entry);
                Ok(())
            })
            .await
            .map_err(log_error)?;
            let checkpoint = audit_observed(port.agents(), port, current, &retained, session, None)
                .await
                .map_err(log_error)?;
            Ok((summary, checkpoint))
        }
    }
}

/// The fields of an Agent that its retirement closes.
// formal: blocked — Encode the closed Agent with its last position and the proof of its log. | BSON | A position above the BSON integer range is refused. | retirement_terminal_log::a_position_beyond_bson_is_corrupt
pub fn terminal_agent_fields(next: &Agent, proof: Document) -> Result<Document, ApplyError> {
    let mut fields = agent_replacement_fields(next).map_err(ApplyError::Domain)?;
    let last = i64::try_from(next.conversation.last_seq);
    fields.insert(
        "last_seq",
        last.map_err(|error| corrupt(error.to_string()))?,
    );
    fields.insert(INTEGRITY_FIELD, proof);
    Ok(fields)
}

/// Take the next fence of a row that is not final, together with the change of the retirement.
// formal: core — Return the fence that this write took. | MongoDB driver and cma-kit-mongo | The write reads the row, advances its fence and compares it in one update. A failed write keeps its driver error. | sandbox_storage::retirement_terminal_log::rules::retired_row_fence
pub async fn preempt_retired_row(
    collection: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    lease: &Document,
    change: Document,
) -> Result<u64, ApplyError> {
    let outcome = preempt_with_fence(collection, session, id, lease.clone(), change)
        .await
        .map_err(|error| match error {
            GuardedWriteError::Mongo(error) => ApplyError::Driver(error),
            GuardedWriteError::Invalid(detail) => corrupt(detail),
        })?;
    retired_row_fence(outcome, ApplyError::Domain(SandboxStoreError::Conflict))
}

// formal: blocked — Keep the driver error or the refusal of the log as it is. | MongoDB driver error and Layer 2 store error | Names the same two ends for the retirement. | retirement_terminal_log::a_failed_log_read_keeps_its_own_error
fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(error) => ApplyError::Domain(error),
    }
}

// formal: no decision — Report stored data that cannot be used.
fn corrupt(detail: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(detail))
}
