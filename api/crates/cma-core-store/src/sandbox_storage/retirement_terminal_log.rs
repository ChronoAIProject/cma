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

fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(error) => ApplyError::Domain(error),
    }
}

fn corrupt(detail: String) -> ApplyError {
    ApplyError::Domain(SandboxStoreError::Corrupt(detail))
}
