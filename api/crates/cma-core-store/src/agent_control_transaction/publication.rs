//! Write the Agent of one control and the log entries of its interrupted turn.
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogCheckpoint};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

use super::ApplyError;
use crate::{
    agent_access_requests::worker_rules::exactly_one_match,
    agent_log_segments::{
        read_format,
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::{publish_existing, AggregateUpdate, PublicationInput, PublicationStore},
        TransactionLogError,
    },
    agent_log_storage::{
        append_readback::CompleteLogReader,
        complete_scan::IntegrityFailurePolicy,
        legacy_append::{carry_integrity_for_revision, prepare_append, trusted_summary_at_head},
        scan_telemetry::ScanCaller,
        summary::LogSummary,
        INTEGRITY_FIELD,
    },
    agent_restart_receipt::RecordedRestart,
    agent_worker_capacity::rules::CapacityLog,
    agent_worker_transaction::publication_write::rules::{published_log, PublishedLog},
    control_publication_error::PublicationError,
    work_publication, CoreStore, DOCUMENT_SCHEMA_VERSION,
};
use cma_kit_mongo::signed;

pub mod rules;
use rules::{control_interrupts, legacy_step, proved_history, LegacyStep};

/// Close the budget of the turn that a Stop ends, at this time and on this session.
pub type SettleStopBudget<S> = for<'a> fn(
    &'a S,
    &'a Agent,
    &'a str,
    &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>>;

/// Return the summary of the whole log with a checkpoint of all its entries.
// formal: core — Use the stored proof only with a valid checkpoint, else read every entry again. | MongoDB driver, BSON and Layer 2 checkpoint | The scan reports a damaged log without a quarantine. | agent_control_transaction::publication::rules::proved_history
async fn legacy_summary<S: CompleteLogReader<Caller = ScanCaller>>(
    store: &S,
    current: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<LogSummary, TransactionLogError> {
    if let Some(summary) = trusted_summary_at_head(store, current, row, session).await? {
        if proved_history(summary.semantic().map(|checkpoint| checkpoint.valid)) {
            return Ok(summary);
        }
    }
    let mut entries = Vec::new();
    let mut keep = |entry| {
        entries.push(entry);
        Ok(())
    };
    let summary = store
        .scan_in_transaction(
            ScanCaller::RecoveryProof,
            &current.id,
            current.conversation.last_seq,
            session,
            IntegrityFailurePolicy::ReportOnly,
            &mut keep,
        )
        .await?;
    let semantic = AgentLogCheckpoint::from_entries(current, &entries)?;
    Ok(summary.with_semantic(semantic))
}

/// Record a control and give its session back to the caller.
// formal: no decision — Return the session of the finished publication.
pub async fn record<'session, S>(
    source: (&S, &CoreStore),
    settle_budget: SettleStopBudget<S>,
    mut scope: TransactionScope<'session>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<(Option<RecordedRestart>, &'session mut ClientSession), ApplyError>
where
    S: PublicationStore<Identity = TransactionIdentity> + CompleteLogReader<Caller = ScanCaller>,
{
    let recorded = record_in_scope(source, settle_budget, &mut scope, row, input, update).await?;
    Ok((recorded, scope.release()))
}

/// Close the budget of an interrupted turn, then write the control in the format of its log.
// formal: core — Close the budget exactly when one of the entries interrupts a turn, and before the first write. | MongoDB driver, BSON and Layer 2 log entry | The rule reads the kinds of all entries in their order. Also decided by agent_worker_transaction::publication_write::rules::published_log. | agent_control_transaction::publication::rules::control_interrupts
pub async fn record_in_scope<S>(
    (store, core): (&S, &CoreStore),
    settle_budget: SettleStopBudget<S>,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<Option<RecordedRestart>, PublicationError>
where
    S: PublicationStore<Identity = TransactionIdentity> + CompleteLogReader<Caller = ScanCaller>,
{
    let entries: Vec<_> = (input.logs.iter())
        .map(|entry| CapacityLog::from(&entry.kind))
        .collect();
    if control_interrupts(&entries) {
        let at = &input.operation.appended_at;
        settle_budget(store, input.current, at, scope.session()).await?;
    }
    let segmented = read_format(row)?.is_some();
    if let PublishedLog::Legacy = published_log::<()>(None, segmented) {
        return record_legacy((store, core), scope.session(), row, input, update).await;
    }
    let recorded = publish_existing(store, scope, input, update).await?;
    Ok(Some(RecordedRestart::Segmented(Box::new(recorded))))
}

/// Write the Agent over the row that the filter names, then its entries behind the proved log.
// formal: core — Append entries only behind a history with a valid checkpoint, which stays valid with them. | MongoDB driver, BSON and Layer 2 checkpoint | A control without an entry carries the stored proof. A row that no longer matches writes no entry. Also decided by agent_control_transaction::publication::rules::legacy_step and agent_access_requests::worker_rules::exactly_one_match. | agent_control_transaction::publication::rules::proved_history
async fn record_legacy<S: CompleteLogReader<Caller = ScanCaller>>(
    (store, core): (&S, &CoreStore),
    session: &mut ClientSession,
    row: &Document,
    input: PublicationInput<'_>,
    mut update: AggregateUpdate,
) -> Result<Option<RecordedRestart>, PublicationError> {
    let PublicationInput {
        current,
        next,
        logs,
        capacity,
        ..
    } = input;
    let interruption = match legacy_step(logs.len()) {
        LegacyStep::Append => {
            let summary = legacy_summary(store, current, row, session).await?;
            let unsettled = PublicationError::LegacyTurnUnsettled;
            let checkpoint = summary.semantic().ok_or(unsettled)?;
            let semantic = checkpoint.after_append(logs, next)?;
            if !proved_history(Some(semantic.valid)) {
                return Err(PublicationError::LegacyTurnUnsettled);
            }
            let prepared =
                prepare_append(current, &summary, logs, next.revision, semantic, capacity)?;
            let last = signed(next.conversation.last_seq, "agent log sequence")
                .map_err(SandboxStoreError::Corrupt)?;
            update.fields.insert(INTEGRITY_FIELD, prepared.integrity);
            update.fields.insert("last_seq", last);
            Some(prepared.documents)
        }
        LegacyStep::Carry => {
            carry_integrity_for_revision(row, current, next, &mut update.fields)?;
            None
        }
    };
    update
        .filter
        .insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
    let filter = work_publication::for_collection(&core.agents(), update.filter)
        .map_err(mongodb::error::Error::custom)
        .map_err(TransactionLogError::Driver)?;
    let applied = core
        .agents()
        .update_one(filter, doc! {"$set": update.fields})
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    if !exactly_one_match(applied.matched_count) {
        return Err(PublicationError::LegacyConflict);
    }
    let Some(documents) = interruption else {
        return Ok(None);
    };
    for document in documents {
        core.agent_log_rows()
            .clone_with_type::<RawDocumentBuf>()
            .insert_one(document)
            .session(&mut *session)
            .await
            .map_err(TransactionLogError::Driver)?;
    }
    Ok(Some(RecordedRestart::Legacy(logs.to_vec())))
}
