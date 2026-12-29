//! Explicit complete audit; all fallbacks keep caller accounting.
use super::*;
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::{
    cooperative_budget::Policy,
    execution_sections::Clock,
    task_audit::{measure_evidence_read, EvidenceRead},
};
use cma_core_store::agent_log_reader_rules::creation_lineage;
use futures_util::TryStreamExt;
use mongodb::options::ReadConcern;
use std::future::IntoFuture;

#[path = "scan_options.rs"]
mod options;
pub(in crate::store) use options::ScanOptions;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::store) enum IntegrityFailurePolicy {
    Quarantine,
    ReportOnly,
}

struct CompleteScanOptions {
    snapshot: bool,
    failure_policy: IntegrityFailurePolicy,
}

pub(in crate::store) async fn scan_complete_log_with_session<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    scan_complete_log_with_policy(
        caller,
        store,
        agent_id,
        last_seq,
        session,
        IntegrityFailurePolicy::Quarantine,
        visit,
    )
    .await
}

pub(in crate::store) async fn scan_complete_log_with_policy<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    failure_policy: IntegrityFailurePolicy,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    scan_complete_log(
        caller,
        store,
        agent_id,
        last_seq,
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy,
        },
        visit,
    )
    .await
}

pub(in crate::store) async fn scan_complete_log_with_snapshot_session<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    scan_complete_log_with_snapshot_policy(
        caller,
        store,
        agent_id,
        last_seq,
        session,
        IntegrityFailurePolicy::Quarantine,
        visit,
    )
    .await
}

pub(in crate::store) async fn scan_complete_log_with_snapshot_policy<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    failure_policy: IntegrityFailurePolicy,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    scan_complete_log(
        caller,
        store,
        agent_id,
        last_seq,
        session,
        CompleteScanOptions {
            snapshot: true,
            failure_policy,
        },
        visit,
    )
    .await
}

async fn scan_complete_log<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    options: CompleteScanOptions,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let CompleteScanOptions {
        snapshot,
        failure_policy,
    } = options;
    let find = store.agents.find_one(doc! { "_id": agent_id.as_str() });
    let find = if snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    };
    let row = measure_evidence_read(EvidenceRead::Agent, find.session(&mut *session))
        .await
        .map_err(TransactionLogError::Driver)?;
    let agent = row
        .as_ref()
        .map(crate::store::agents::read_agent)
        .transpose()
        .map_err(TransactionLogError::Domain)?;
    if let (Some(row), Some(agent)) = (row.as_ref(), agent.as_ref()) {
        if crate::store::agent_log_segments::read_format(row)?.is_some() {
            // Legacy callers must migrate to the format-aware reader. Never
            // audit or quarantine a valid segmented prefix as an oversized v1 log.
            return Err(SandboxStoreError::Unavailable(
                "segmented history requires a bounded reader".into(),
            )
            .into());
        }
        let proof = proof::validate_summary(store, agent, row, caller, session, snapshot).await;
        if let Err(error) = proof {
            if failure_policy == IntegrityFailurePolicy::Quarantine
                && matches!(
                    &error,
                    TransactionLogError::Domain(SandboxStoreError::Corrupt(_))
                )
            {
                let _ = session.abort_guarded().await;
                proof::quarantine_row(store, row).await?;
            }
            return Err(error);
        }
    }
    scan_validated(
        caller,
        store,
        (agent_id, last_seq),
        (agent.as_ref(), row.as_ref()),
        session,
        options,
        visit,
    )
    .await
}

/// Use one Agent snapshot for the trusted-prefix check and its complete audit fallback.
pub(in crate::store) async fn publication_summary(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut mongodb::ClientSession,
) -> Result<LogSummary, TransactionLogError> {
    if let Some(summary) = trusted_summary(store, agent, row, caller, session, false).await? {
        return Ok(summary);
    }
    let mut entries = Vec::new();
    let summary = scan_validated(
        caller,
        store,
        (&agent.id, agent.conversation.last_seq),
        (Some(agent), Some(row)),
        session,
        CompleteScanOptions {
            snapshot: false,
            failure_policy: IntegrityFailurePolicy::Quarantine,
        },
        |entry| {
            entries.push(entry);
            Ok(())
        },
    )
    .await?;
    let checkpoint = semantic::audit_observed(store, agent, &entries, session, Some(row)).await?;
    Ok(summary.with_semantic(checkpoint))
}

async fn scan_validated<F>(
    caller: ScanCaller,
    store: &MongoSandboxStore,
    target: (&AgentId, u64),
    observed: (Option<&Agent>, Option<&Document>),
    session: &mut mongodb::ClientSession,
    options: CompleteScanOptions,
    mut visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let (agent_id, last_seq) = target;
    let (agent, row) = observed;
    let CompleteScanOptions {
        snapshot,
        failure_policy,
    } = options;
    let mut visitor_failed = false;
    let result = scan_collection(
        caller,
        &store.agent_log,
        agent_id,
        last_seq,
        session,
        ScanOptions::new(snapshot, store.scan_cooperation),
        |entry| {
            if let (
                Some(agent),
                layer2_core::sandbox::AgentLogKind::Created {
                    workspace_id,
                    worktree_id,
                },
            ) = (agent, &entry.kind)
            {
                if !creation_lineage(
                    entry.seq,
                    workspace_id.as_str(),
                    worktree_id.as_str(),
                    agent.workspace_id.as_str(),
                    agent.creation_worktree_id().as_str(),
                ) {
                    return Err(SandboxStoreError::Corrupt(
                        "Agent creation log lineage does not match".into(),
                    ));
                }
            }
            let result = visit(entry);
            visitor_failed |= result.is_err();
            result
        },
    )
    .await;
    if failure_policy == IntegrityFailurePolicy::Quarantine
        && !visitor_failed
        && matches!(
            &result,
            Err(TransactionLogError::Domain(
                SandboxStoreError::Corrupt(_)
                    | SandboxStoreError::SequenceConflict
                    | SandboxStoreError::AgentLogCapacityExceeded
            ))
        )
    {
        let _ = session.abort_guarded().await;
        if let Some(row) = row {
            proof::quarantine_row(store, row).await?;
        }
    }
    result
}

pub(in crate::store) async fn scan_collection<F, C: Clock>(
    caller: ScanCaller,
    collection: &mongodb::Collection<Document>,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    options: ScanOptions<C>,
    visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let scan = scan_rows(
        caller,
        collection,
        agent_id,
        last_seq,
        session,
        ScanMode {
            options,
            known_corrupt: false,
        },
        visit,
    );
    measure_evidence_read(EvidenceRead::LegacyScan, scan).await
}

pub(super) async fn scan_corruption(
    caller: ScanCaller,
    collection: &mongodb::Collection<Document>,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    options: ScanOptions,
) -> Result<LogSummary, TransactionLogError> {
    let scan = scan_rows(
        caller,
        collection,
        agent_id,
        last_seq,
        session,
        ScanMode {
            options,
            known_corrupt: true,
        },
        |_| Ok(()),
    );
    measure_evidence_read(EvidenceRead::LegacyScan, scan).await
}

struct ScanMode<C> {
    options: ScanOptions<C>,
    known_corrupt: bool,
}
impl MongoSandboxStore {
    pub(crate) fn with_scan_cooperation(mut self, enabled: bool) -> Self {
        self.scan_cooperation = Policy::enabled(enabled);
        self
    }
}

async fn scan_rows<F, C: Clock>(
    caller: ScanCaller,
    collection: &mongodb::Collection<Document>,
    agent_id: &AgentId,
    last_seq: u64,
    session: &mut mongodb::ClientSession,
    mode: ScanMode<C>,
    mut visit: F,
) -> Result<LogSummary, TransactionLogError>
where
    F: FnMut(AgentLogEntry) -> Result<(), SandboxStoreError>,
{
    let mut observation = crate::store::agent_log_telemetry::Scan::with_clock(
        caller,
        mode.options.cooperation,
        mode.options.clock,
    );
    let (max_entries, max_bytes) = mode.options.limits;
    if last_seq > max_entries {
        tracing::warn!(
            limit_kind = "physical_entries",
            existing_entries = last_seq,
            max_entries,
            "Agent log capacity rejected"
        );
        return Err(capacity_error().into());
    }
    let mut read = crate::store::mongo_read_telemetry::Read::find(collection.name());
    let raw_log = collection.clone_with_type::<RawDocumentBuf>();
    let find = raw_log
        .find(mongodb::bson::doc! { "agent_id": agent_id.as_str() })
        .sort(mongodb::bson::doc! { "seq": 1 })
        .limit(i64::try_from(max_entries + 1).unwrap_or(i64::MAX));
    let find = if caller == ScanCaller::CommandReconciliation {
        find.batch_size(COMMAND_SCAN_BATCH_SIZE)
    } else {
        find
    };
    let find = if mode.options.snapshot {
        find.read_concern(ReadConcern::snapshot())
    } else {
        find
    };
    let mut entry_count = 0_u64;
    let mut encoded_bytes = 0_usize;
    let mut head_hash = [0_u8; HASH_BYTES];
    // Keep row validation independent of cursor delivery so every path retains
    // the same sequence, capacity, hash and visitor failure boundaries.
    let mut consume = |raw: &mongodb::bson::RawDocument,
                       observation: &mut crate::store::agent_log_telemetry::Scan<C>|
     -> Result<(), TransactionLogError> {
        let document_bytes = raw.as_bytes().len();
        observation.document(document_bytes);
        read.document(document_bytes);
        let document = Document::try_from(raw).map_err(|error| {
            TransactionLogError::Domain(SandboxStoreError::Corrupt(error.to_string()))
        })?;
        let entry = read_entry(&document).map_err(TransactionLogError::Domain)?;
        let expected = entry_count.checked_add(1);
        if expected != Some(entry.seq) || entry.seq > last_seq {
            return Err(TransactionLogError::Domain(
                SandboxStoreError::SequenceConflict,
            ));
        }
        encoded_bytes = encoded_bytes
            .checked_add(document_bytes)
            .filter(|total| *total <= max_bytes)
            .ok_or_else(|| {
                tracing::warn!(
                    limit_kind = "physical_bytes",
                    scanned_entries = entry_count,
                    scanned_bytes = encoded_bytes,
                    document_bytes,
                    max_bytes,
                    "Agent log capacity rejected"
                );
                capacity_error()
            })
            .map_err(TransactionLogError::Domain)?;
        visit(entry).map_err(TransactionLogError::Domain)?;
        entry_count = expected.unwrap_or_default();
        if entry_count == last_seq {
            head_hash = hash_raw(raw.as_bytes());
        }
        Ok(())
    };
    // Both paths observe initial-find suspension, but only cursor advancement
    // contributes to driver-poll timing. Keep the session and query unchanged.
    if mode.options.raw_batches {
        let mut cursor = observation
            .observe(find.session(&mut *session).batch(), false)
            .await
            .map_err(TransactionLogError::Driver)?;
        while let Some(batch) = observation
            .observe(cursor.stream(session).try_next(), true)
            .await
            .map_err(TransactionLogError::Driver)?
        {
            // The ordinary cursor copies every document in a ready batch before
            // returning a row. Borrowing lets checkpoints separate that work;
            // it needs neither smaller server batches nor additional checkouts.
            for item in batch.doc_slices().map_err(TransactionLogError::Driver)? {
                consume(batch_document(item)?, &mut observation)?;
                observation.checkpoint().await;
            }
        }
    } else {
        let mut cursor = observation
            .observe(find.session(&mut *session).into_future(), false)
            .await
            .map_err(TransactionLogError::Driver)?;
        while let Some(raw) = observation
            .observe(cursor.stream(session).try_next(), true)
            .await
            .map_err(TransactionLogError::Driver)?
        {
            consume(raw.as_ref(), &mut observation)?;
            observation.checkpoint().await;
        }
    }
    if entry_count != last_seq {
        return Err(TransactionLogError::Domain(
            SandboxStoreError::SequenceConflict,
        ));
    }
    // A known hash/identity conflict stays a failed complete validation even
    // when the structural traversal alone accepts the changed payload.
    if !mode.known_corrupt {
        observation.complete();
    }
    read.complete();
    Ok(LogSummary {
        entry_count,
        encoded_bytes,
        head_hash,
        semantic: None,
    })
}

fn batch_document(
    item: Result<mongodb::bson::RawBsonRef<'_>, mongodb::bson::error::Error>,
) -> Result<&mongodb::bson::RawDocument, TransactionLogError> {
    let item = item
        .map_err(mongodb::error::Error::from)
        .map_err(TransactionLogError::Driver)?;
    // A malformed wire batch is a driver failure, not stored-history corruption
    // eligible for quarantine. Stored row validation still happens in consume.
    item.as_document().ok_or_else(|| {
        TransactionLogError::Driver(mongodb::error::Error::custom(
            "invalid document in cursor batch",
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::RawBsonRef;

    #[test]
    fn batch_documents_borrow_rows_and_classify_invalid_wire_items_as_driver_errors() {
        let raw = RawDocumentBuf::from_bytes(doc! { "seq": 1 }.to_vec().unwrap()).unwrap();
        let borrowed = batch_document(Ok(RawBsonRef::Document(&raw))).unwrap();
        assert!(std::ptr::eq(borrowed, raw.as_ref()));
        let decode_error =
            <mongodb::bson::error::Error as serde::de::Error>::custom("malformed wire item");
        for item in [Ok(RawBsonRef::Null), Err(decode_error)] {
            assert!(matches!(
                batch_document(item),
                Err(TransactionLogError::Driver(_))
            ));
        }
    }
}
