//! Exact receipt reconciliation in one majority-visible snapshot. A read can
//! prove Recorded, never KnownAbort. Missing/unavailable evidence stays Unknown.
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::{
    bson::{doc, Binary},
    options::ReadConcern,
    ClientSession,
};

use super::{
    corrupt, digest,
    publication::{Publication, PublicationIdentity},
    read_format, read_head, visit_range, LogRange,
};
use crate::store::{
    agent_log_integrity::TransactionLogError, agents::read_agent, sandbox_mongo::MongoSandboxStore,
};

pub(in crate::store) use cma_core_store::agent_log_segments::writer_reconcile::Outcome;
use cma_core_store::agent_log_segments::writer_reconcile::{self as storage, driver};

#[path = "writer_keyed_replay.rs"]
mod keyed;
pub(in crate::store) use keyed::replay;

/// `expected` and `logs` are the original attempted result, not a reconstructed
/// result against the latest lease. Related domain receipts are also checked by
/// the caller before acknowledging its external effect/checkpoint.
/// The caller supplies a snapshot session; this helper neither retries nor writes.
pub(in crate::store) async fn reconcile(
    store: &MongoSandboxStore,
    operation: &PublicationIdentity,
    expected: &Agent,
    logs: &[AgentLogEntry],
    result: &Binary,
    session: &mut ClientSession,
) -> Result<Outcome, SandboxStoreError> {
    let mut phase = super::telemetry::Phase::new("reconcile", false);
    let result = Box::pin(reconcile_mode(
        store, operation, expected, logs, result, session, true,
    ))
    .await;
    phase.reconciliation(&result);
    result
}

pub(in crate::store) async fn reconcile_transaction(
    store: &MongoSandboxStore,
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

pub(in crate::store) async fn reconcile_scoped(
    store: &MongoSandboxStore,
    operation: &PublicationIdentity,
    expected: &Agent,
    logs: &[AgentLogEntry],
    result: &Binary,
    scope: &mut super::transaction_scope::TransactionScope<'_>,
) -> Result<Outcome, SandboxStoreError> {
    reconcile_transaction(store, operation, expected, logs, result, scope.session()).await
}

async fn reconcile_mode(
    store: &MongoSandboxStore,
    operation: &PublicationIdentity,
    expected: &Agent,
    logs: &[AgentLogEntry],
    result: &Binary,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Outcome, SandboxStoreError> {
    let Some(receipt) = storage::attempted_receipt(
        &store.segment_logs.publications,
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
    if read_format(&row)?.is_none() {
        return Err(corrupt());
    }
    let current = read_agent(&row)?;
    let head = read_head(store, &row, session, snapshot)
        .await
        .map_err(error)?;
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
                if logs.get(offset) != Some(&entry) {
                    return Err(corrupt());
                }
                offset += 1;
                Ok(())
            },
        )
        .await
        .map_err(error)?;
        if offset != logs.len() {
            return Err(corrupt());
        }
    }
    Ok(Outcome::Recorded(Box::new(receipt)))
}

/// Verify a publication retained by an immutable domain receipt. The domain
/// adapter validates its request identity and expected event kinds separately.
pub(in crate::store) async fn retained(
    store: &MongoSandboxStore,
    expected: &Publication,
    current: &Agent,
    row: &mongodb::bson::Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    expected.validate()?;
    if read_format(row)?.is_none()
        || read_agent(row)? != *current
        || expected.agent_id != current.id.as_str()
        || expected.incarnation != digest::incarnation(current)
    {
        return Err(corrupt().into());
    }
    storage::require_retained_receipt(
        &store.segment_logs.publications,
        expected,
        session,
        snapshot,
    )
    .await?;
    let head = read_head(store, row, session, snapshot).await?;
    verify_head(store, expected, current, &head, session, snapshot).await?;
    let count = u16::try_from(expected.last_seq - expected.expected_seq).map_err(|_| corrupt())?;
    let mut entries = Vec::with_capacity(usize::from(count));
    visit_range(
        store,
        &head,
        LogRange {
            after: expected.expected_seq as u64,
            through: expected.last_seq as u64,
            limit: count.max(1),
        },
        session,
        snapshot,
        |entry| {
            if entry.appended_at != expected.appended_at {
                return Err(corrupt());
            }
            entries.push(entry);
            Ok(())
        },
    )
    .await?;
    if entries.len() != usize::from(count) {
        return Err(corrupt().into());
    }
    Ok(entries)
}

async fn verify_head(
    store: &MongoSandboxStore,
    receipt: &Publication,
    current: &Agent,
    head: &super::Head,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<(), SandboxStoreError> {
    storage::verify_head(
        &store.segment_logs.seals,
        receipt,
        current,
        head,
        session,
        snapshot,
    )
    .await
}

fn error(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => driver(error),
    }
}
