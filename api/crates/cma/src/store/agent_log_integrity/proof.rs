//! Bounded trusted-prefix checks and fail-closed invalidation.
use super::*;
use crate::store::agent_log_segments::capture::preview_budget::PreviewBudget;
use crate::store::task_audit::{measure_evidence_read, EvidenceRead};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_core_store::agent_log_reader_rules::{legacy_quarantine_matched, legacy_tail_matches};
use cma_core_store::agent_log_storage::legacy_proof::rules::{
    prefix_admission, PrefixAdmission, PrefixLimits, StoredPrefix,
};
use cma_core_store::agent_log_storage::{
    legacy_after_head_filter, legacy_integrity_point, write_legacy_quarantine, LegacyQuarantine,
};

pub(super) async fn validate_summary(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    caller: ScanCaller,
    session: &mut mongodb::ClientSession,
    snapshot: bool,
) -> Result<Option<LogSummary>, TransactionLogError> {
    let result = read_only_summary(store, agent, row, session, snapshot).await;
    if !row.contains_key(QUARANTINE_FIELD)
        && matches!(
            &result,
            Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
        )
    {
        // Preserve the known corruption classification even when its structural
        // audit succeeds; callers own any transaction abort and quarantine.
        let _ = scan::scan_corruption(
            caller,
            &store.agent_log,
            &agent.id,
            agent.conversation.last_seq,
            session,
            crate::store::agent_log_integrity::ScanOptions::new(snapshot, store.scan_cooperation),
        )
        .await;
    }
    result
}

/// Shared proof only: no audit, metadata write, or transaction lifecycle effects.
pub(super) async fn read_only_summary(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut mongodb::ClientSession,
    snapshot: bool,
) -> Result<Option<LogSummary>, TransactionLogError> {
    read_only_summary_budgeted(store, agent, row, session, snapshot, None).await
}

pub(super) async fn read_only_summary_budgeted(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut mongodb::ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
) -> Result<Option<LogSummary>, TransactionLogError> {
    let proof = read_only_summary_and_tail(store, agent, row, session, snapshot, budget).await?;
    Ok(proof.map(|(summary, _)| summary))
}

// formal: blocked — Qualify the stored prefix before its tail row and any later row are read. | cross-crate call | Core Store proves legacy_proof::rules::prefix_admission, which joins position, shape and the lazy match of a valid current checkpoint. This function decodes the rows, lends the two questions about the Agent and reads the tail also for an older proof. | store::sandbox_mongo_integration_tests::command_ledger_tests::execution_tests::bounded_compatibility_tests::metadata_decision_table_separates_fallback_from_corruption
async fn read_only_summary_and_tail(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut mongodb::ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget>,
) -> Result<Option<(LogSummary, Option<AgentLogEntry>)>, TransactionLogError> {
    if row.contains_key(QUARANTINE_FIELD) {
        return Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(
            "Agent log integrity is quarantined".into(),
        )));
    }
    let parsed = parse_integrity(row)?;
    let Some(integrity) = parsed else {
        if agent.conversation.last_seq == 0
            && summary_point(
                store,
                doc! { "agent_id": agent.id.as_str() },
                true,
                session,
                snapshot,
                budget.as_deref_mut(),
            )
            .await?
            .is_some()
        {
            return Err(SandboxStoreError::Corrupt(
                "legacy zero-head Agent has retained log rows".into(),
            )
            .into());
        }
        return Ok(None);
    };
    let admission = prefix_admission(
        StoredPrefix {
            head: integrity.head_seq,
            entries: integrity.entry_count,
            bytes: integrity.encoded_bytes,
            through: integrity.semantic.through_seq,
            history: &integrity.history_identity,
            head_hash: &integrity.head_hash,
        },
        || history_identity(agent),
        integrity.bound_agent_revision,
        (agent.conversation.last_seq, agent.revision),
        PrefixLimits {
            entries: PHYSICAL_AGENT_LOG_ENTRIES,
            bytes: PHYSICAL_AGENT_LOG_BYTES,
        },
        integrity.semantic.valid,
        || integrity.semantic.matches_agent(agent),
    );
    if admission == PrefixAdmission::Ahead {
        return Err(SandboxStoreError::Corrupt(
            "Agent log integrity is ahead of the Agent head or revision".into(),
        )
        .into());
    }
    if admission == PrefixAdmission::Corrupt {
        return Err(
            SandboxStoreError::Corrupt("Agent log integrity metadata is corrupt".into()).into(),
        );
    }
    let tail = if integrity.head_seq > 0 {
        let raw = summary_point(
            store,
            // Match the same owner of the log row as the sequence scan before
            // returning a trusted tail's payload to the integrity validator.
            doc! { "_id": log_id(&agent.id, integrity.head_seq), "agent_id": agent.id.as_str() },
            false,
            session,
            snapshot,
            budget.as_deref_mut(),
        )
        .await?;
        let Some(raw) = raw else {
            return Err(SandboxStoreError::Corrupt(
                "Agent log integrity tail row is missing".into(),
            )
            .into());
        };
        let entry = Document::try_from(&raw)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
            .and_then(|document| read_entry(&document));
        let entry = entry?;
        if !legacy_tail_matches(
            entry.agent_id == agent.id,
            entry.seq,
            integrity.head_seq,
            false,
        ) || hash_raw(raw.as_bytes()) != integrity.head_hash
        {
            return Err(
                SandboxStoreError::Corrupt("Agent log integrity tail proof failed".into()).into(),
            );
        }
        Some(entry)
    } else {
        None
    };
    if admission == PrefixAdmission::Stale {
        return Ok(None);
    }
    let extra_filter = legacy_after_head_filter(
        agent.id.as_str(),
        (integrity.head_seq > 0).then_some(integrity.head_seq as i64),
    );
    let extra = summary_point(store, extra_filter, true, session, snapshot, budget).await?;
    if extra.is_some() {
        return Err(SandboxStoreError::Corrupt(
            "Agent log has rows beyond its trusted head".into(),
        )
        .into());
    }
    if !integrity.semantic.valid {
        return Ok(None);
    }
    let summary = LogSummary {
        entry_count: integrity.entry_count,
        encoded_bytes: integrity.encoded_bytes,
        head_hash: integrity.head_hash,
        semantic: Some(integrity.semantic),
    };
    Ok(Some((summary, tail)))
}

/// Persist invalidation outside the failed transaction. Fence the immutable
/// incarnation and monotonic observed prefix, not its mutable revision: a
/// concurrent append/revision-only write cannot repair a damaged prefix and
/// must not erase the audit's finding. Explicit recovery must revalidate after
/// this marker is written before clearing it.
pub(in crate::store) async fn quarantine_row(
    store: &MongoSandboxStore,
    row: &Document,
) -> Result<(), TransactionLogError> {
    let observed = crate::store::agents::read_agent(row).map_err(TransactionLogError::Domain)?;
    let head = signed(observed.conversation.last_seq, "quarantined log head")
        .map_err(SandboxStoreError::Corrupt)?;
    let result = write_legacy_quarantine(
        &store.agents,
        LegacyQuarantine {
            agent_id: observed.id.as_str(),
            creation_key: &observed.creation_key,
            creation_fingerprint: &observed.creation_fingerprint,
            created_at: &observed.created_at,
            workspace_id: observed.workspace_id.as_str(),
            observed_head: head,
        },
    )
    .await
    .map_err(TransactionLogError::Driver)?;
    if !legacy_quarantine_matched(result.matched_count) {
        return Err(SandboxStoreError::Corrupt(
            "Agent history changed before quarantine could be persisted".into(),
        )
        .into());
    }
    fleet::telemetry::record(fleet::telemetry::Event::QuarantineWritten);
    Ok(())
}

/// Read the summary and authenticated tail from the caller's MongoDB session.
/// An authenticated empty history has a summary and no tail.
pub(in crate::store) async fn trusted_summary_and_tail_at_head(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    session: &mut mongodb::ClientSession,
) -> Result<Option<(LogSummary, Option<AgentLogEntry>)>, TransactionLogError> {
    // Settlement charges the current tail, so refuse a stale anchor before
    // the integrity check can read its earlier log row.
    if !parse_integrity(row)?.is_some_and(|integrity| {
        integrity.head_seq == agent.conversation.last_seq
            && integrity.bound_agent_revision == agent.revision
    }) {
        return Ok(None);
    }
    // A pinned snapshot time requires snapshot read concern on both point reads.
    let snapshot = session.snapshot_time().is_some();
    read_only_summary_and_tail(store, agent, row, session, snapshot, None).await
}

pub(in crate::store) async fn trusted_summary(
    store: &MongoSandboxStore,
    agent: &Agent,
    row: &Document,
    caller: ScanCaller,
    session: &mut mongodb::ClientSession,
    snapshot: bool,
) -> Result<Option<LogSummary>, TransactionLogError> {
    let result = validate_summary(store, agent, row, caller, session, snapshot).await;
    // Reconciliation retains a command-specific disposition in this same
    // transaction. It reports proof failures without quarantining the Agent.
    if caller != ScanCaller::CommandReconciliation
        && matches!(
            &result,
            Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_)))
        )
    {
        let _ = session.abort_guarded().await;
        super::quarantine_row(store, row).await?;
    }
    if store.bounded_log_enabled(&agent.id) {
        use super::fleet::telemetry::{record, Event};
        if row.contains_key(QUARANTINE_FIELD) {
            record(Event::Quarantined);
        }
        match &result {
            Ok(Some(_)) => record(Event::WriteScanAvoided),
            Ok(None) => record(Event::Fallback),
            Err(_) => {}
        }
        result
    } else {
        result.map(|_| None)
    }
}

pub(super) async fn point_read(
    store: &MongoSandboxStore,
    filter: Document,
    id_only: bool,
    session: &mut mongodb::ClientSession,
    snapshot: bool,
) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
    let mut observation = crate::store::mongo_read_telemetry::Read::find(store.agent_log.name());
    let collection = store.agent_log.clone_with_type::<RawDocumentBuf>();
    let find = legacy_integrity_point(&collection, filter, id_only, snapshot);
    let raw = measure_evidence_read(EvidenceRead::LegacyIntegrityPoint, find.session(session))
        .await
        .map_err(TransactionLogError::Driver)?;
    if let Some(raw) = &raw {
        observation.document(raw.as_bytes().len());
    }
    observation.complete();
    Ok(raw)
}

async fn summary_point(
    store: &MongoSandboxStore,
    filter: Document,
    id_only: bool,
    session: &mut mongodb::ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget>,
) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
    if let Some(budget) = budget {
        budget.raw(&store.agent_log, filter, None, session).await
    } else {
        point_read(store, filter, id_only, session, snapshot).await
    }
}
