//! Bounded trusted-prefix checks and fail-closed invalidation.
use super::{
    activation_telemetry::{record, Event},
    legacy_after_head_filter, legacy_integrity_point,
    metadata::history_identity,
    parse_integrity,
    scan_options::PHYSICAL_AGENT_LOG_BYTES,
    semantic_audit::SemanticAuditTerminal,
    summary::LogSummary,
    write_legacy_quarantine, LegacyQuarantine, LogIntegrity, INTEGRITY_HASH_BYTES as HASH_BYTES,
    QUARANTINE_FIELD,
};
use crate::{
    agent_log_codec::{log_id, read_entry},
    agent_log_reader_rules::legacy_quarantine_matched,
    agent_log_segments::{
        log_store::SegmentLogStore,
        preview_budget::PreviewBudget,
        projection::point::rules::{read_path, ReadPath},
        read_observation::{ReadObservation, ReadPort},
        writer_plan::PHYSICAL_AGENT_LOG_ENTRIES,
        TransactionLogError,
    },
    task_audit::{measure_evidence_read, EvidenceRead},
};
use cma_kit_mongo::signed;
use futures_util::future::BoxFuture;
use layer2_core::{
    ids::AgentId,
    sandbox::{store::SandboxStoreError, Agent, AgentLogEntry},
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

pub mod read;
#[doc(hidden)]
pub mod rules;

use rules::{
    anchor_current, audits_corruption, disclosure, log_is_empty, notes_quarantine,
    prefix_admission, prefix_outcome, proof_start, quarantines, tail_proved, PrefixAdmission,
    PrefixLimits, PrefixOutcome, ProofResult, ProofStart, ScanNote, StoredPrefix, TailRow,
};

pub type LogVisit<'a> = dyn FnMut(AgentLogEntry) -> Result<(), SandboxStoreError> + Send + 'a;

/// The application's scans and rollout choice for one legacy log.
pub trait LegacyProofStore: SegmentLogStore + SemanticAuditTerminal {
    type Caller: Copy + PartialEq + Send + Sync;

    fn bounded_log_enabled(&self, agent_id: &AgentId) -> bool;
    fn hash_head(&self) -> fn(&[u8]) -> [u8; HASH_BYTES];

    /// The only caller that records its own disposition of a damaged log in the same transaction.
    fn disposition_caller() -> Self::Caller;

    /// Account a structural audit of a log that is already known to be damaged.
    fn audit_corruption<'a>(
        &'a self,
        agent: &'a Agent,
        caller: Self::Caller,
        session: &'a mut ClientSession,
        snapshot: bool,
    ) -> BoxFuture<'a, ()>;

    /// Scan every row up to this position on the caller's session.
    fn scan_log<'a>(
        &'a self,
        caller: Self::Caller,
        agent_id: &'a AgentId,
        through: u64,
        session: &'a mut ClientSession,
        snapshot: bool,
        visit: &'a mut LogVisit<'a>,
    ) -> BoxFuture<'a, Result<LogSummary, TransactionLogError>>;
}

// formal: blocked — Name the result of a prefix check. | MongoDB driver error and Layer 2 store error | Decided by rules::audits_corruption, rules::quarantines and rules::disclosure from this view. | agent_log_legacy_proof::a_prefix_check_has_four_results
#[doc(hidden)]
pub fn proof_result<T>(result: &Result<Option<T>, TransactionLogError>) -> ProofResult {
    match result {
        Ok(Some(_)) => ProofResult::Proved,
        Ok(None) => ProofResult::Unproved,
        Err(TransactionLogError::Domain(SandboxStoreError::Corrupt(_))) => ProofResult::Corrupt,
        Err(_) => ProofResult::Refused,
    }
}

// formal: no decision — Return the original corruption refusal.
fn corrupt(reason: &str) -> TransactionLogError {
    SandboxStoreError::Corrupt(reason.into()).into()
}

// formal: core — Audit new damage and preserve its classification. | MongoDB driver | Ignore the result of the structural audit; callers own any abort and quarantine. | agent_log_storage::legacy_proof::rules::audits_corruption
pub async fn validate_summary<S: LegacyProofStore>(
    store: &S,
    agent: &Agent,
    row: &Document,
    caller: S::Caller,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<LogSummary>, TransactionLogError> {
    let result = read_only_summary(store, agent, row, session, snapshot).await;
    if audits_corruption(row.contains_key(QUARANTINE_FIELD), proof_result(&result)) {
        store
            .audit_corruption(agent, caller, session, snapshot)
            .await;
    }
    result
}

/// Shared proof only: no audit, metadata write, or transaction lifecycle effects.
// formal: core — Check the prefix without a preview budget. | agent_log_storage::legacy_proof::rules::prefix_admission
pub async fn read_only_summary<S: LegacyProofStore>(
    store: &S,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<LogSummary>, TransactionLogError> {
    read_only_summary_budgeted(store, agent, row, session, snapshot, None).await
}

// formal: core — Check the prefix and return its summary without the tail. | agent_log_storage::legacy_proof::rules::prefix_admission
async fn read_only_summary_budgeted<S: LegacyProofStore>(
    store: &S,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<S::Reads>>,
) -> Result<Option<LogSummary>, TransactionLogError> {
    let proof = read_only_summary_and_tail(store, agent, row, session, snapshot, budget).await?;
    Ok(proof.map(|(summary, _)| summary))
}

// formal: core — Qualify the stored prefix before its tail row and any later row are read. | BSON, MongoDB driver and domain checkpoint | Start with proof_start, authenticate the tail also for an older proof, and accept a current one only through prefix_outcome. | agent_log_storage::legacy_proof::rules::prefix_admission
async fn read_only_summary_and_tail<S: LegacyProofStore>(
    store: &S,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    snapshot: bool,
    mut budget: Option<&mut PreviewBudget<S::Reads>>,
) -> Result<Option<(LogSummary, Option<AgentLogEntry>)>, TransactionLogError> {
    let quarantined = row.contains_key(QUARANTINE_FIELD);
    let last = agent.conversation.last_seq;
    let integrity = match proof_start(quarantined, last, || parse_integrity(row))? {
        ProofStart::Quarantined => return Err(corrupt("Agent log integrity is quarantined")),
        ProofStart::ProbeEmptyLog => {
            let owned = doc! { "agent_id": agent.id.as_str() };
            let found = summary_point(store, owned, true, session, snapshot, budget).await?;
            if !log_is_empty(found.as_ref()) {
                return Err(corrupt("legacy zero-head Agent has retained log rows"));
            }
            return Ok(None);
        }
        ProofStart::Unproved => return Ok(None),
        ProofStart::Stored(integrity) => integrity,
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
        (last, agent.revision),
        PrefixLimits {
            entries: PHYSICAL_AGENT_LOG_ENTRIES,
            bytes: PHYSICAL_AGENT_LOG_BYTES,
        },
        integrity.semantic.valid,
        || integrity.semantic.matches_agent(agent),
    );
    match admission {
        PrefixAdmission::Ahead => {
            return Err(corrupt(
                "Agent log integrity is ahead of the Agent head or revision",
            ))
        }
        PrefixAdmission::Corrupt => {
            return Err(corrupt("Agent log integrity metadata is corrupt"));
        }
        PrefixAdmission::Stale | PrefixAdmission::Current => {}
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
        .await?
        .ok_or_else(|| corrupt("Agent log integrity tail row is missing"))?;
        Some(authenticated_tail(
            agent,
            &integrity,
            &raw,
            store.hash_head(),
        )?)
    } else {
        None
    };
    if matches!(admission, PrefixAdmission::Stale) {
        return Ok(None);
    }
    let extra_filter = legacy_after_head_filter(
        agent.id.as_str(),
        (integrity.head_seq > 0).then_some(integrity.head_seq as i64),
    );
    let extra = summary_point(store, extra_filter, true, session, snapshot, budget).await?;
    match prefix_outcome(extra.as_ref(), integrity.semantic.valid) {
        PrefixOutcome::Corrupt => Err(corrupt("Agent log has rows beyond its trusted head")),
        PrefixOutcome::Unproved => Ok(None),
        PrefixOutcome::Proved => Ok(Some((
            LogSummary {
                entry_count: integrity.entry_count,
                encoded_bytes: integrity.encoded_bytes,
                head_hash: integrity.head_hash,
                semantic: Some(integrity.semantic),
            },
            tail,
        ))),
    }
}

// formal: core — Decode the stored tail and bind its Agent, sequence and raw digest to the proof. | BSON and SHA-256 | Hash the original bytes with the caller's head digest. | agent_log_storage::legacy_proof::rules::tail_proved
#[doc(hidden)]
pub fn authenticated_tail(
    agent: &Agent,
    integrity: &LogIntegrity,
    raw: &RawDocumentBuf,
    hash_head: fn(&[u8]) -> [u8; HASH_BYTES],
) -> Result<AgentLogEntry, TransactionLogError> {
    let entry = Document::try_from(raw)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
        .and_then(|document| read_entry(&document))?;
    let digest = hash_head(raw.as_bytes());
    let row = TailRow {
        agent: entry.agent_id.as_str(),
        sequence: entry.seq,
        digest: &digest,
    };
    if !tail_proved(
        row,
        agent.id.as_str(),
        integrity.head_seq,
        &integrity.head_hash,
    ) {
        return Err(corrupt("Agent log integrity tail proof failed"));
    }
    Ok(entry)
}

/// Persist invalidation outside the failed transaction. Fence the immutable
/// incarnation and monotonic observed prefix, not its mutable revision: a
/// concurrent append/revision-only write cannot repair a damaged prefix and
/// must not erase the audit's finding. Explicit recovery must revalidate after
/// this marker is written before clearing it.
// formal: core — Quarantine the exact observed Agent, or report that its history changed. | BSON and MongoDB driver | Decode the observed Agent and require one matched row before the write is counted. | agent_log_reader_rules::legacy_quarantine_matched
pub async fn quarantine_row<S: LegacyProofStore>(
    store: &S,
    row: &Document,
) -> Result<(), TransactionLogError> {
    let observed = S::Reads::read_agent(row).map_err(TransactionLogError::Domain)?;
    let head = signed(observed.conversation.last_seq, "quarantined log head")
        .map_err(SandboxStoreError::Corrupt)?;
    let result = write_legacy_quarantine(
        store.agents(),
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
        return Err(corrupt(
            "Agent history changed before quarantine could be persisted",
        ));
    }
    record(Event::QuarantineWritten);
    Ok(())
}

/// Read the summary and authenticated tail from the caller's MongoDB session.
/// An authenticated empty history has a summary and no tail.
// formal: core — Refuse a stale anchor before its earlier log row can be read. | BSON and MongoDB driver | Settlement charges the current tail, and a pinned snapshot time requires snapshot reads. | agent_log_storage::legacy_proof::rules::anchor_current
pub async fn trusted_summary_and_tail_at_head<S: LegacyProofStore>(
    store: &S,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<Option<(LogSummary, Option<AgentLogEntry>)>, TransactionLogError> {
    let anchor = parse_integrity(row)?.map(|proof| (proof.head_seq, proof.bound_agent_revision));
    if !anchor_current(anchor, (agent.conversation.last_seq, agent.revision)) {
        return Ok(None);
    }
    let snapshot = session.snapshot_time().is_some();
    read_only_summary_and_tail(store, agent, row, session, snapshot, None).await
}

// formal: core — Quarantine a damaged log for every caller but the one that keeps its own disposition. | MongoDB driver | Abort before the quarantine write, then disclose and count the proof through disclosure. | agent_log_storage::legacy_proof::rules::quarantines
pub async fn trusted_summary<S: LegacyProofStore>(
    store: &S,
    agent: &Agent,
    row: &Document,
    caller: S::Caller,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<LogSummary>, TransactionLogError> {
    let result = validate_summary(store, agent, row, caller, session, snapshot).await;
    let observed = proof_result(&result);
    let exception = S::disposition_caller();
    let same = <S::Caller as PartialEq>::eq;
    if quarantines(&caller, &exception, same, observed) {
        store.abort(session).await;
        quarantine_row(store, row).await?;
    }
    let bounded = store.bounded_log_enabled(&agent.id);
    if notes_quarantine(bounded, row.contains_key(QUARANTINE_FIELD)) {
        record(Event::Quarantined);
    }
    let disclosed = disclosure(bounded, observed);
    match disclosed.scan {
        Some(ScanNote::Avoided) => record(Event::WriteScanAvoided),
        Some(ScanNote::Fallback) => record(Event::Fallback),
        None => {}
    }
    result.map(|summary| summary.filter(|_| disclosed.summary))
}

// formal: core — Read one log row, or only its identity, on the caller's session. | MongoDB driver and application read accounting | Count the returned bytes before the read is complete. | agent_log_storage::read_plan::legacy_point
pub async fn point_read<S: LegacyProofStore>(
    store: &S,
    filter: Document,
    id_only: bool,
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
    let mut observation = S::Reads::find(store.agent_log().name());
    let collection = store.agent_log().clone_with_type::<RawDocumentBuf>();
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

// formal: core — Read through the caller's preview budget when there is one, otherwise as one measured point. | MongoDB driver | Keep the caller's session, filter and read concern. | agent_log_segments::projection::point::rules::read_path
async fn summary_point<S: LegacyProofStore>(
    store: &S,
    filter: Document,
    id_only: bool,
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<S::Reads>>,
) -> Result<Option<RawDocumentBuf>, TransactionLogError> {
    match read_path(budget, snapshot) {
        ReadPath::Budgeted { budget } => budget.raw(store.agent_log(), filter, None, session).await,
        ReadPath::Point { snapshot } => point_read(store, filter, id_only, session, snapshot).await,
    }
}
