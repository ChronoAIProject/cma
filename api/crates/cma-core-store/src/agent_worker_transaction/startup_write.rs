//! Write the Agent and the log of a startup on the claimed row.
use layer2_core::sandbox::{store::AgentStartupClaim, Agent, AgentLogEntry};
use mongodb::{
    bson::{doc, Document},
    ClientSession,
};
use std::fmt::Display;

use super::{
    publication_write::{
        prior_checkpoint,
        rules::{published_log, startup_space, PublishedLog},
    },
    startup_readback::log_failure,
    startup_ready::READY_RECEIPT,
};
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_log_segments::{
        log_store::AgentLogs,
        publication::{request_digest, result_digest, PublicationIdentity},
        read_format,
        read_observation::ReadPort,
        startup_failure::lineage::startup_write_filter,
        transaction_scope::TransactionScope,
        writer_commit::{publish_existing, AggregateUpdate, PublicationInput},
        writer_plan::capacity::AppendCapacity,
        TransactionLogError,
    },
    agent_log_storage::{
        complete_scan::{complete, CompleteScanOptions, IntegrityFailurePolicy},
        legacy_append::prepare_append,
        scan_telemetry::ScanCaller,
        INTEGRITY_FIELD,
    },
    conversation_checkpoint_storage::carry_fields,
    guarded::{GuardedWriteError, TransitionOutcome},
    sandbox_storage::agent_records::agent_replacement_fields,
    CoreStore,
};

/// The ready Agent of one startup with its log, its receipt and its runtime.
pub struct StartupReadyWrite<'a> {
    pub row: &'a Document,
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry; 2],
    pub receipt: Document,
    pub attachment: Document,
    pub claim: &'a AgentStartupClaim,
}

/// The next Agent of a startup with the update that has to match the claimed row.
pub struct StartupAppend<'a> {
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry],
    pub fields: Document,
    pub filter: Document,
}

// formal: no decision — Report a refused value with its own text.
fn invalid(error: impl Display) -> GuardedWriteError {
    GuardedWriteError::Invalid(error.to_string())
}

/// Name the publication of a ready Agent by the effect key of its claim.
#[doc(hidden)]
// formal: blocked — Digest the ready Agent with its log and name it by the key of its effect. | Serde, SHA-256 and std::fmt | The time is that of the first entry. | startup_write::a_ready_publication_is_named_by_its_effect
pub fn ready_identity(
    claim: &AgentStartupClaim,
    next: &Agent,
    logs: &[AgentLogEntry; 2],
) -> Result<PublicationIdentity, GuardedWriteError> {
    let effect = claim.lease.effect_keys(claim.agent.id.as_str());
    Ok(PublicationIdentity {
        key: effect
            .supervisor_operation_key("publish_agent_ready")
            .to_string(),
        fingerprint: request_digest(&(next, logs)).map_err(invalid)?,
        appended_at: logs[0].appended_at.clone(),
    })
}

/// Write the ready Agent and its log, after the claimed row is pinned in this transaction.
// formal: core — Pin the claimed row, then publish on its segments or behind its proved log. | MongoDB driver and BSON | A row that no longer matches the claim supersedes the startup. Also decided by agent_access_requests::worker_rules::exactly_one_match. | agent_worker_transaction::publication_write::rules::published_log
pub async fn write_startup_ready<A: Sync, P: ReadPort>(
    (store, core): (AgentLogs<'_, A, P>, &CoreStore),
    write: StartupReadyWrite<'_>,
    scope: &mut TransactionScope<'_>,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let StartupReadyWrite {
        row,
        current,
        next,
        logs,
        receipt,
        attachment,
        claim,
    } = write;
    let mut fields = agent_replacement_fields(next).map_err(invalid)?;
    carry_fields(row, current, next, &mut fields).map_err(invalid)?;
    fields.insert(READY_RECEIPT, receipt);
    fields.insert("runtime_attachment", attachment);
    let filter = startup_write_filter(row, claim)?;
    let pin = doc! {"$inc": {"agent_startup_claim_revision": 1_i64}};
    let pinned = scope
        .update_one(&core.agents(), filter.clone(), pin)
        .await?;
    if !exactly_one_match(pinned.matched_count) {
        return Ok(TransitionOutcome::Superseded);
    }
    let segmented = read_format(row).map_err(invalid)?.is_some();
    if let PublishedLog::Legacy = published_log::<()>(None, segmented) {
        let append = StartupAppend {
            current,
            next,
            logs,
            fields,
            filter,
        };
        return append_startup((store, core), append, scope.session()).await;
    }
    let operation = ready_identity(claim, next, logs)?;
    let input = PublicationInput {
        operation: &operation,
        current,
        next,
        logs,
        capacity: AppendCapacity::Normal,
        result_digest: result_digest(next).map_err(invalid)?,
    };
    publish_existing(store, scope, input, AggregateUpdate { filter, fields })
        .await
        .map_err(log_failure)?;
    Ok(TransitionOutcome::Applied)
}

/// Append the log of a startup behind the complete log that this transaction reads.
// formal: core — Write the next Agent over the row that the filter names, then its rows. | MongoDB driver and BSON | The scan reports a damaged log without a quarantine. A row that no longer matches supersedes the startup. Also decided by agent_worker_transaction::publication_write::rules::startup_space. | agent_access_requests::worker_rules::exactly_one_match
pub async fn append_startup<A: Sync, P: ReadPort>(
    (store, core): (AgentLogs<'_, A, P>, &CoreStore),
    append: StartupAppend<'_>,
    session: &mut ClientSession,
) -> Result<TransitionOutcome, GuardedWriteError> {
    let StartupAppend {
        current,
        next,
        logs,
        mut fields,
        filter,
    } = append;
    let mut entries = Vec::new();
    let keep = |entry| {
        entries.push(entry);
        Ok(())
    };
    let summary = complete(
        store,
        ScanCaller::UnknownCommitProof,
        &current.id,
        current.conversation.last_seq,
        &mut *session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::ReportOnly,
        },
        keep,
    )
    .await
    .map_err(log_failure)?;
    let prior = prior_checkpoint(store, current, (&summary, &entries), session)
        .await
        .map_err(log_failure)?;
    let checkpoint = prior.after_append(logs, next).map_err(invalid)?;
    let space = startup_space(next.status);
    let prepared = prepare_append(current, &summary, logs, next.revision, checkpoint, space)
        .map_err(invalid)?;
    fields.insert(INTEGRITY_FIELD, prepared.integrity);
    let last = i64::try_from(next.conversation.last_seq).map_err(invalid)?;
    fields.insert("last_seq", last);
    let updated = core
        .agents()
        .update_one(filter, doc! {"$set": fields})
        .session(&mut *session)
        .await?;
    if !exactly_one_match(updated.matched_count) {
        return Ok(TransitionOutcome::Superseded);
    }
    core.insert_log_batch(&prepared.documents, session)
        .await
        .map_err(append_failure)?;
    Ok(TransitionOutcome::Applied)
}

#[doc(hidden)]
// formal: blocked — Keep the driver error of a log row, and report every other one as a failed append. | MongoDB error types | Each category keeps its answer. | startup_write::a_taken_position_fails_the_append
pub fn append_failure(error: TransactionLogError) -> GuardedWriteError {
    match error {
        TransactionLogError::Driver(error) => error.into(),
        TransactionLogError::Domain(_) => invalid("failed to append Agent startup log"),
    }
}
