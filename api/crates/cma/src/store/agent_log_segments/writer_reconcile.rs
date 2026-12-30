//! Exact receipt reconciliation in one majority-visible snapshot. A read can
//! prove Recorded, never KnownAbort. Missing/unavailable evidence stays Unknown.
use cma_core_store::{
    agent_log_reader_rules::{
        publication_head_covers, publication_predecessor, publication_result_matches,
        publication_row_matches, publication_seal_matches, PublicationCoverage,
    },
    agent_log_storage::publication_readback::read_point,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::{bson::Binary, ClientSession};

use super::{
    collections::collection,
    corrupt, digest,
    publication::{self, Publication, PublicationIdentity},
    read_format, read_head, visit_range, LogRange, Seal, PUBLICATIONS, SEGMENTS,
};
use crate::store::{
    agent_log_integrity::{ensure_append_batch_size, TransactionLogError},
    agents::read_agent,
    sandbox_mongo::MongoSandboxStore,
};

pub(in crate::store) enum Outcome {
    Recorded(Box<Publication>),
    Unknown,
}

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
    operation.validate()?;
    ensure_append_batch_size(logs.len())?;
    let incarnation = digest::incarnation(expected);
    let receipt = read_point(
        &collection(store, PUBLICATIONS),
        &publication::identity(expected.id.as_str(), &incarnation, &operation.key),
        session,
        snapshot,
    )
    .await
    .map_err(driver)?;
    let Some(row) = receipt else {
        return Ok(Outcome::Unknown);
    };
    let receipt = Publication::read(row)?;
    receipt.matches_request(expected, operation)?;
    if !publication_result_matches(
        (receipt.result_revision, expected.revision),
        (receipt.last_seq, expected.conversation.last_seq),
        receipt.expected_seq,
        logs.len(),
        receipt.result_digest == *result,
    ) || logs.iter().enumerate().any(|(offset, entry)| {
        !publication_row_matches(
            receipt.first_seq,
            offset,
            entry.seq,
            entry.agent_id == expected.id,
        )
    }) {
        return Err(corrupt());
    }
    let row = read_point(&store.agents, expected.id.as_str(), session, snapshot)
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
    let actual = read_point(
        &collection(store, PUBLICATIONS),
        &expected.id,
        session,
        snapshot,
    )
    .await
    .map_err(TransactionLogError::Driver)?
    .ok_or_else(corrupt)?;
    if Publication::read(actual)? != *expected {
        return Err(corrupt().into());
    }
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
    if !publication_head_covers(
        &PublicationCoverage {
            agent_revision: receipt.result_revision as u64,
            head_revision: receipt.head_revision,
            last_seq: receipt.last_seq,
            active_ordinal: receipt.active_ordinal,
        },
        &PublicationCoverage {
            agent_revision: current.revision,
            head_revision: head.revision,
            last_seq: head.last_seq,
            active_ordinal: head.active_ordinal,
        },
        head.incarnation == receipt.incarnation,
        head.previous_seal == receipt.previous_seal,
    ) {
        return Err(corrupt());
    }
    if let Some(ordinal) = publication_predecessor(receipt.active_ordinal) {
        let seal = read_point(
            &collection(store, SEGMENTS),
            &Seal::identity(&head.agent_id, &head.incarnation, ordinal),
            session,
            snapshot,
        )
        .await
        .map_err(driver)?
        .ok_or_else(corrupt)?;
        let seal = Seal::read(seal)?;
        if !publication_seal_matches(
            (
                &seal.agent_id,
                &seal.incarnation,
                seal.ordinal,
                seal.end_seq,
            ),
            (
                &head.agent_id,
                &head.incarnation,
                ordinal,
                receipt.expected_seq,
            ),
            receipt.previous_seal.as_ref() == Some(&seal.seal_digest),
        ) {
            return Err(corrupt());
        }
    }
    Ok(())
}

fn error(error: TransactionLogError) -> SandboxStoreError {
    match error {
        TransactionLogError::Domain(error) => error,
        TransactionLogError::Driver(error) => driver(error),
    }
}

fn driver(_: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable("Agent log publication outcome remains unresolved".into())
}
