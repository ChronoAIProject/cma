//! Exact receipt reconciliation in one majority-visible snapshot. A read can
//! prove Recorded, never KnownAbort. Missing/unavailable evidence stays Unknown.
use crate::agent_log_segments::log_store::AgentLogs;
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::{
    bson::{doc, Binary, Document},
    options::ReadConcern,
    ClientSession,
};

use super::{
    capture::CaptureScope,
    corrupt, digest,
    publication::{Publication, PublicationIdentity},
    read_format,
    read_observation::ReadPort,
    reads::{
        certified::{read_head, visit_range},
        LogRange,
    },
    telemetry::Phase,
    writer_reconcile::{self as storage, driver, Outcome},
    Head, TransactionLogError,
};
use crate::agent_log_storage::legacy_proof::rules::reads_legacy;

mod keyed;
#[doc(hidden)]
pub mod rules;
pub use keyed::replay;
use rules::{
    attempted_row, recorded_time, retained_log_applies, retained_rows, retained_source,
    rows_settled,
};

/// `expected` and `logs` are the original attempted result, not a reconstructed
/// result against the latest lease. Related domain receipts are also checked by
/// the caller before acknowledging its external effect/checkpoint.
/// The caller supplies a snapshot session; this helper neither retries nor writes.
// formal: core — Name what the reconciliation found. | Process clock and metrics facade | Forward the caller's snapshot and return the result unchanged. The rows name their own rule. | agent_log_segments::telemetry::rules::work_outcome
pub async fn reconcile<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    operation: &PublicationIdentity,
    expected: &Agent,
    logs: &[AgentLogEntry],
    result: &Binary,
    session: &mut ClientSession,
) -> Result<Outcome, SandboxStoreError> {
    let mut phase = Phase::new("reconcile", false);
    let result = Box::pin(reconcile_mode(
        store, operation, expected, logs, result, session, true,
    ))
    .await;
    phase.reconciliation(&result);
    result
}

// formal: blocked — Reconcile inside the caller's transaction. | Boxed future and MongoDB driver | No choice here. Decided by agent_log_segments::writer_readback::rules::rows_settled. | agent_log_segment_readback::an_unanswered_read_never_settles_a_publication
pub async fn reconcile_transaction<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    operation: &PublicationIdentity,
    expected: &Agent,
    logs: &[AgentLogEntry],
    result: &Binary,
    session: &mut ClientSession,
) -> Result<Outcome, SandboxStoreError> {
    Box::pin(reconcile_mode(
        store, operation, expected, logs, result, session, false,
    ))
    .await
}

// formal: no decision — Reconcile inside the caller's exclusive transaction.
pub async fn reconcile_scoped<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    operation: &PublicationIdentity,
    expected: &Agent,
    logs: &[AgentLogEntry],
    result: &Binary,
    scope: &mut impl CaptureScope,
) -> Result<Outcome, SandboxStoreError> {
    reconcile_transaction(store, operation, expected, logs, result, scope.session()).await
}

// formal: core — Accept the next stored row only as the next attempted entry. | Agent log entry | Report another row as corrupt. | agent_log_segments::writer_readback::rules::attempted_row
fn settle_row(
    logs: &[AgentLogEntry],
    offset: usize,
    entry: &AgentLogEntry,
) -> Result<usize, SandboxStoreError> {
    attempted_row(logs, offset, entry, <AgentLogEntry as PartialEq>::eq).ok_or_else(corrupt)
}

// formal: core — Refuse a receipt whose Agent has no segmented log. | BSON | Read the stored format of the row. | agent_log_storage::legacy_proof::rules::reads_legacy
fn require_segmented(row: &Document) -> Result<(), SandboxStoreError> {
    if reads_legacy(read_format(row)?.as_ref()) {
        return Err(corrupt());
    }
    Ok(())
}

// formal: core — Record an attempt only when every original row is stored. | BSON and MongoDB driver | Read the receipt first, then the Agent, the head and the exact range on the same session. The receipt, the format, the head and each row name their own rules. | agent_log_segments::writer_readback::rules::rows_settled
async fn reconcile_mode<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    operation: &PublicationIdentity,
    expected: &Agent,
    logs: &[AgentLogEntry],
    result: &Binary,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Outcome, SandboxStoreError> {
    let Some(receipt) = storage::attempted_receipt(
        &store.segments.publications,
        operation,
        expected,
        logs,
        result,
        session,
        snapshot,
    )
    .await?
    else {
        return Ok(Outcome::Unknown);
    };
    let query = store.agents.find_one(doc! {"_id":expected.id.as_str()});
    let query = if snapshot {
        query.read_concern(ReadConcern::snapshot())
    } else {
        query
    };
    let row = query
        .session(&mut *session)
        .await
        .map_err(driver)?
        .ok_or_else(corrupt)?;
    require_segmented(&row)?;
    let current = P::read_agent(&row)?;
    let head = read_head(store, &row, session, snapshot)
        .await
        .map_err(publication_error)?;
    verify_head(store, &receipt, &current, &head, session, snapshot).await?;
    if !logs.is_empty() {
        let mut offset = 0;
        visit_range(
            store,
            &head,
            LogRange {
                after: receipt.expected_seq as u64,
                through: receipt.last_seq as u64,
                limit: logs.len() as u16,
            },
            session,
            snapshot,
            |entry| {
                offset = settle_row(logs, offset, &entry)?;
                Ok(())
            },
        )
        .await
        .map_err(publication_error)?;
        if !rows_settled(offset, logs.len()) {
            return Err(corrupt());
        }
    }
    Ok(Outcome::Recorded(Box::new(receipt)))
}

/// Verify a publication retained by an immutable domain receipt. The domain
/// adapter validates its request identity and expected event kinds separately.
// formal: core — Return the original rows of a retained publication of exactly this Agent. | BSON and MongoDB driver | Bind the receipt to the current head before its range is read on the same session. Also decided by agent_log_segments::writer_readback::rules::retained_source. | agent_log_segments::writer_readback::rules::retained_log_applies
pub async fn retained<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    expected: &Publication,
    current: &Agent,
    row: &Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    expected.validate()?;
    let applies = retained_log_applies(reads_legacy(read_format(row)?.as_ref()), || {
        P::read_agent(row).map(|stored| {
            retained_source(
                &stored,
                current,
                <Agent as PartialEq>::eq,
                (&expected.agent_id, current.id.as_str()),
                (&expected.incarnation, &digest::incarnation(current)),
            )
        })
    })?;
    if !applies {
        return Err(corrupt().into());
    }
    storage::require_retained_receipt(&store.segments.publications, expected, session, snapshot)
        .await?;
    let head = read_head(store, row, session, snapshot).await?;
    verify_head(store, expected, current, &head, session, snapshot).await?;
    let rows = retained_rows(expected.expected_seq, expected.last_seq).ok_or_else(corrupt)?;
    let mut entries = Vec::with_capacity(usize::from(rows.count));
    visit_range(
        store,
        &head,
        LogRange {
            after: expected.expected_seq as u64,
            through: expected.last_seq as u64,
            limit: rows.limit,
        },
        session,
        snapshot,
        |entry| {
            if !recorded_time(&entry.appended_at, &expected.appended_at) {
                return Err(corrupt());
            }
            entries.push(entry);
            Ok(())
        },
    )
    .await?;
    if !rows_settled(entries.len(), usize::from(rows.count)) {
        return Err(corrupt().into());
    }
    Ok(entries)
}

// formal: core — Supply the original seal collection to the receipt check. | agent_log_segments::writer_reconcile::rules::receipt_head
async fn verify_head<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    receipt: &Publication,
    current: &Agent,
    head: &Head,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), SandboxStoreError> {
    storage::verify_head(
        &store.segments.seals,
        receipt,
        current,
        head,
        session,
        snapshot,
    )
    .await
}

// formal: blocked — Keep a domain error and report a driver error as an unresolved publication. | MongoDB driver error | The driver's text is not disclosed. | agent_log_segment_readback::a_transaction_error_keeps_its_domain_refusal
#[doc(hidden)]
pub fn publication_error(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => driver(error),
    }
}
