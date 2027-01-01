//! Read-only captured source. Unsupported contexts refuse before any write.
use super::{
    active_proof::{self, prepare::rules::preceding_ordinal},
    capture_legacy,
    capture_point_context::{self, LegacyPointContext, PointContext},
    capture_point_rules::permits_point_sequences,
    corrupt,
    log_store::{agent_database, log_database},
    preview_budget::PreviewBudget,
    projection, read_format,
    read_observation::ReadPort,
    reads::{self, metadata},
    snapshot, Head, TransactionLogError,
};
use crate::agent_log_segments::log_store::AgentLogs;
use crate::agent_log_segments::transaction_scope::TransactionIdentity;
use crate::agent_log_storage::scan_telemetry::ScanCaller;
use crate::{
    agent_log_storage::{
        legacy_proof::{
            read::{legacy_proof_for_context, preview_legacy_proof},
            rules::{agent_unchanged, reads_legacy},
        },
        ACTIVE_PROOFS,
    },
    agent_stop_evidence::rules::required_value,
    segment_response::IndexedCapture,
};
use cma_kit_mongo::majority_collection;
use futures_util::future::BoxFuture;
use layer2_core::{
    dependency_diagnostics::response_integrity::Branch,
    ids::AgentId,
    sandbox::{
        store::SandboxStoreError, Agent, AgentLogEntry, AgentLogProjectionState, AgentReplyPreview,
    },
};
use mongodb::{
    bson::{doc, Binary, Document, Timestamp},
    ClientSession, Collection,
};

#[doc(hidden)]
pub mod rules;
mod segmented;

pub use super::capture_point_context::PointFormat as CapturedFormat;
pub use rules::CaptureMode;
use rules::{
    capture_source, database_matches, permits_session, snapshot_matches, CaptureSource,
    SnapshotStamp,
};

/// An exclusive transaction. Only its owner can establish the identity of a capture.
pub trait CaptureScope: Send {
    type Identity;

    fn identity(&self) -> Self::Identity;
    fn require(&self, identity: &Self::Identity) -> Result<(), SandboxStoreError>;
    fn session(&mut self) -> &mut ClientSession;
    fn find_agent<'a>(
        &'a mut self,
        agents: &'a Collection<Document>,
        filter: Document,
    ) -> BoxFuture<'a, mongodb::error::Result<Option<Document>>>;
}

pub struct CapturedLog<I> {
    agent: Agent,
    format: CapturedFormat,
    incarnation: String,
    latest_entry: Option<AgentLogEntry>,
    projection: AgentLogProjectionState,
    max_opened_generation: u64,
    max_retired_generation: u64,
    active_head: Head,
    active_leaf_digests: Binary,
    context: SourceContext<I>,
}

impl<I> CapturedLog<I> {
    // formal: no decision — Return the captured Agent.
    pub fn agent(&self) -> &Agent {
        &self.agent
    }
    // formal: no decision — Return the captured format.
    pub fn format(&self) -> CapturedFormat {
        self.format
    }
    // formal: no decision — Return the last captured position.
    pub fn through(&self) -> u64 {
        self.agent.conversation.last_seq
    }
    // formal: no decision — Return the captured incarnation.
    pub fn incarnation(&self) -> &str {
        &self.incarnation
    }
    // formal: no decision — Return the latest captured row.
    pub fn latest_entry(&self) -> Option<&AgentLogEntry> {
        self.latest_entry.as_ref()
    }
    // formal: no decision — Return the captured projection.
    pub fn projection(&self) -> &AgentLogProjectionState {
        &self.projection
    }
    // formal: no decision — Return the captured opened generation.
    pub fn max_opened_generation(&self) -> u64 {
        self.max_opened_generation
    }
    // formal: no decision — Return the captured retired generation.
    pub fn max_retired_generation(&self) -> u64 {
        self.max_retired_generation
    }
    // formal: no decision — Return the captured Head.
    pub fn active_head(&self) -> &Head {
        &self.active_head
    }
    // formal: no decision — Return the captured leaf digests.
    pub fn active_leaf_digests(&self) -> &Binary {
        &self.active_leaf_digests
    }
}

enum SourceContext<I> {
    Snapshot {
        session_id: Document,
        at: Timestamp,
        database: String,
    },
    Transaction {
        identity: I,
        database: String,
    },
}

// formal: core — Capture the unchanged Agent of one snapshot from its stored format. | BSON and MongoDB driver | Refuse a raw transaction with permits_session before any read, compare the Agent before its format, and give an export its own bounds. | agent_log_segments::capture::rules::capture_source
pub async fn capture<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    session: &mut ClientSession,
    mode: CaptureMode,
) -> Result<CapturedLog<TransactionIdentity>, TransactionLogError> {
    if !permits_session(mode) {
        return Err(pending());
    }
    let (row, at) = read_snapshot(store, current, session, None).await?;
    let actual = P::read_agent(&row)?;
    if !agent_unchanged(&actual, current, <Agent as PartialEq>::eq) {
        Branch::Snapshot.record();
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    let context = SourceContext::Snapshot {
        session_id: session.id().clone(),
        at,
        database: store.agents.namespace().db,
    };
    source(
        store,
        current,
        &row,
        session,
        context,
        mode,
        true,
        ScanCaller::Other,
    )
    .await
}

// formal: core — Forward the Agent collection namespace and the caller session. | agent_log_segments::snapshot::rules::snapshot_cursor
async fn read_snapshot<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    session: &mut ClientSession,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<(Document, Timestamp), TransactionLogError> {
    snapshot::agent_budgeted::<P>(
        &agent_database(store),
        &store.agents.namespace().coll,
        current.id.as_str(),
        session,
        budget,
    )
    .await
}

// formal: core — Read captured points only in the snapshot that captured them. | MongoDB driver | Check the context with snapshot_matches, then the requested positions. | agent_log_segments::capture::rules::snapshot_matches
pub async fn points<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    captured: &CapturedLog<TransactionIdentity>,
    sequences: &[u64],
    session: &mut ClientSession,
    mode: CaptureMode,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    captured.validate_snapshot(store, session, mode)?;
    validate_sequences(captured, sequences)?;
    read_captured_points(store, captured, sequences, session, true).await
}

// formal: core — Refuse positions outside the captured log. | Layer 2 store error | Report an invalid page. | agent_log_segments::capture_point_rules::permits_point_sequences
fn validate_sequences<I>(
    captured: &CapturedLog<I>,
    sequences: &[u64],
) -> Result<(), TransactionLogError> {
    if !permits_point_sequences(sequences, captured.through()) {
        return Err(SandboxStoreError::InvalidPage.into());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
// formal: core — Read the source that belongs to the stored format and the caller's mode. | BSON and MongoDB driver | An export of a legacy log is refused after its format is read. | agent_log_segments::capture::rules::capture_source
async fn source<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    row: &Document,
    session: &mut ClientSession,
    context: SourceContext<TransactionIdentity>,
    mode: CaptureMode,
    snapshot: bool,
    caller: ScanCaller,
) -> Result<CapturedLog<TransactionIdentity>, TransactionLogError> {
    let limits = match capture_source(mode, read_format(row)?.as_ref()) {
        CaptureSource::Refused => return Err(pending()),
        CaptureSource::Legacy => {
            return capture_legacy_log(store, current, row, session, context, snapshot, caller)
                .await
        }
        CaptureSource::Segmented => segmented::ReadBudget::Standard,
        CaptureSource::Export => segmented::ReadBudget::Export,
    };
    segmented::read(store, current, row, session, context, snapshot, limits).await
}

impl<I> CapturedLog<I> {
    // formal: core — Accept only the session, snapshot time and database of this capture. | MongoDB driver | Pass the stored and current session identity to the rule. | agent_log_segments::capture::rules::snapshot_matches
    pub fn validate_snapshot<A, P>(
        &self,
        store: AgentLogs<'_, A, P>,
        session: &ClientSession,
        mode: CaptureMode,
    ) -> Result<(), TransactionLogError> {
        let SourceContext::Snapshot {
            session_id,
            at,
            database,
        } = &self.context
        else {
            return Err(pending());
        };
        let captured = SnapshotStamp {
            session: session_id,
            time: Some((at.time, at.increment)),
            database,
        };
        let current = SnapshotStamp {
            session: session.id(),
            time: session.snapshot_time().map(|at| (at.time, at.increment)),
            database: &store.agents.namespace().db,
        };
        if !snapshot_matches(mode, captured, current, <Document as PartialEq>::eq) {
            return Err(pending());
        }
        Ok(())
    }
}

impl<I: Send + Sync> IndexedCapture for CapturedLog<I> {
    // formal: no decision — Return the captured Head.
    fn active_head(&self) -> &Head {
        CapturedLog::active_head(self)
    }

    // formal: no decision — Return the last captured position.
    fn through(&self) -> u64 {
        CapturedLog::through(self)
    }
}

// formal: no decision — Return the original refusal of an unsupported source context.
fn pending() -> TransactionLogError {
    SandboxStoreError::Unavailable(
        "certified Agent log capture is not available in this source context".into(),
    )
    .into()
}

pub use crate::sandbox_storage::retirement_prefetch::PrefetchedSegmentedCapture;

/// Capture an already-loaded segmented Agent row in the exclusive transaction
/// scope without repeating its `agents.find_one` read, reusing any prefetched
/// metadata from the same transaction snapshot.
// formal: core — Use only the unchanged segmented Agent of the supplied row. | BSON and MongoDB driver | Refuse a changed Agent before its format is read, and pass every prefetched field to the same source reader. | agent_log_storage::legacy_proof::rules::agent_unchanged
pub async fn capture_transaction_segmented_row<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    row: &Document,
    prefetched: Option<PrefetchedSegmentedCapture>,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Result<CapturedLog<TransactionIdentity>, TransactionLogError> {
    if !agent_unchanged(&P::read_agent(row)?, current, <Agent as PartialEq>::eq) {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    if reads_legacy(read_format(row)?.as_ref()) {
        return Err(SandboxStoreError::Conflict.into());
    }
    let context = SourceContext::Transaction {
        identity: scope.identity(),
        database: store.agents.namespace().db,
    };
    let prefetched = prefetched.map(|prefetched| segmented::PrefetchedFields {
        head: metadata::PrefetchedHead {
            head: prefetched.head,
            corrupt_audit: prefetched.corrupt_audit,
            unexpected_seal: None,
            creation: prefetched.creation_entry,
            outside: None,
            segments_empty: prefetched.segments_empty,
        },
        projection: prefetched.projection,
        active_proof: prefetched.active_proof,
    });
    segmented::read_with(
        store,
        current,
        row,
        scope.session(),
        context,
        false,
        segmented::ReadBudget::Standard,
        prefetched,
    )
    .await
}

/// Only the exclusive scope can establish transaction identity.
// formal: core — Capture without a named scan purpose. | agent_log_storage::legacy_proof::rules::agent_unchanged
pub async fn capture_transaction<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Result<CapturedLog<TransactionIdentity>, TransactionLogError> {
    capture_transaction_for(store, current, scope, ScanCaller::Other).await
}

// formal: core — Read the Agent row in the exclusive transaction and report an absent row as corrupt. | MongoDB driver | The capture of a present row names its own rules. | agent_stop_evidence::rules::required_value
pub async fn capture_transaction_for<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    caller: ScanCaller,
) -> Result<CapturedLog<TransactionIdentity>, TransactionLogError> {
    let row = scope
        .find_agent(store.agents, doc! {"_id":current.id.as_str()})
        .await
        .map_err(TransactionLogError::Driver)?;
    let row = required_value(row, corrupt())?;
    capture_transaction_row(store, current, &row, scope, caller).await
}

/// Use the Agent row already fetched in this exclusive transaction.
// formal: core — Capture only the unchanged Agent of the supplied row. | BSON and MongoDB driver | Bind the capture to the identity of the exclusive transaction before its source is read. | agent_log_storage::legacy_proof::rules::agent_unchanged
pub async fn capture_transaction_row<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    row: &Document,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
    caller: ScanCaller,
) -> Result<CapturedLog<TransactionIdentity>, TransactionLogError> {
    if !agent_unchanged(&P::read_agent(row)?, current, <Agent as PartialEq>::eq) {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    let context = SourceContext::Transaction {
        identity: scope.identity(),
        database: store.agents.namespace().db,
    };
    source(
        store,
        current,
        row,
        scope.session(),
        context,
        CaptureMode::Transaction,
        false,
        caller,
    )
    .await
}

/// Size the exact segment that the conversation writer will hash. Keep the
/// source rows on the server until their total fits the caller's proof budget.
// formal: core — Measure the original segment, with its certificate only when certificates are enabled. | MongoDB driver | Read the Head in the same transaction before the size plan. | agent_log_segments::capture_budget::rules::sizing_start
pub async fn stale_turn_segment_bytes<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    id: &AgentId,
    row: &Document,
    remaining: i64,
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Result<i64, TransactionLogError> {
    let head = reads::certified::read_head(store, row, scope.session(), false).await?;
    let proofs = store
        .active_log_proofs
        .then(|| majority_collection(&agent_database(store), ACTIVE_PROOFS));
    super::capture_budget::stale_turn_segment_bytes(
        store.agent_log,
        proofs.as_ref().map(|proofs| (proofs, row)),
        id,
        &head,
        remaining,
        scope.session(),
    )
    .await
}

// formal: core — Read captured points only in the transaction that captured them. | MongoDB driver | Check the context with database_matches and the exclusive scope, then the requested positions. | agent_log_segments::capture::rules::database_matches
pub async fn points_transaction<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    captured: &CapturedLog<TransactionIdentity>,
    sequences: &[u64],
    scope: &mut impl CaptureScope<Identity = TransactionIdentity>,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    captured.validate_transaction(store, scope)?;
    validate_sequences(captured, sequences)?;
    read_captured_points(store, captured, sequences, scope.session(), false).await
}

impl<I> CapturedLog<I> {
    // formal: core — Accept only the database and the exclusive transaction of this capture. | MongoDB driver and the caller's scope | Compare the database before the scope checks its own identity. | agent_log_segments::capture::rules::database_matches
    pub fn validate_transaction<A, P>(
        &self,
        store: AgentLogs<'_, A, P>,
        scope: &impl CaptureScope<Identity = I>,
    ) -> Result<(), TransactionLogError> {
        let SourceContext::Transaction { identity, database } = &self.context else {
            return Err(pending());
        };
        if !database_matches(database, &store.agents.namespace().db) {
            return Err(pending());
        }
        scope.require(identity)?;
        Ok(())
    }
}

pub enum PreviewSource<I> {
    Legacy(AgentReplyPreview),
    Segmented(Box<CapturedLog<I>>),
}

// formal: core — Preview the unchanged Agent from its stored format within one budget. | BSON and MongoDB driver | Compare the Agent before its format and keep the snapshot context of a segmented source. | agent_log_storage::legacy_proof::rules::agent_unchanged
pub async fn preview<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    current: &Agent,
    session: &mut ClientSession,
    budget: &mut PreviewBudget<P>,
) -> Result<PreviewSource<TransactionIdentity>, TransactionLogError> {
    let (row, at) = read_snapshot(store, current, session, Some(budget)).await?;
    if !agent_unchanged(&P::read_agent(&row)?, current, <Agent as PartialEq>::eq) {
        return Err(SandboxStoreError::SequenceConflict.into());
    }
    if reads_legacy(read_format(&row)?.as_ref()) {
        return preview_legacy_log(store, current, &row, session, budget)
            .await
            .map(PreviewSource::Legacy);
    }
    let context = SourceContext::Snapshot {
        session_id: session.id().clone(),
        at,
        database: store.agents.namespace().db,
    };
    let limits = segmented::ReadBudget::Preview(budget);
    segmented::read(store, current, &row, session, context, true, limits)
        .await
        .map(|log| PreviewSource::Segmented(Box::new(log)))
}

// formal: core — Read preview points only in the snapshot that captured them. | MongoDB driver | Check the context, then the requested positions, and charge every read to the budget. | agent_log_segments::capture::rules::snapshot_matches
pub async fn preview_points<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    source: &CapturedLog<TransactionIdentity>,
    sequences: &[u64],
    session: &mut ClientSession,
    budget: &mut PreviewBudget<P>,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    source.validate_snapshot(store, session, CaptureMode::Snapshot)?;
    validate_sequences(source, sequences)?;
    read_captured_points_budgeted(store, source, sequences, session, true, Some(budget)).await
}

struct LegacyPoint<'a, A, P>(AgentLogs<'a, A, P>);

impl<A: Sync, P: ReadPort> LegacyPointContext for LegacyPoint<'_, A, P> {
    // formal: core — Use the original legacy integrity reader and session. | agent_log_storage::legacy_proof::rules::disclosure
    async fn prove_legacy<'a>(
        &'a self,
        agent: &'a Agent,
        row: &'a Document,
        session: &'a mut ClientSession,
        snapshot: bool,
    ) -> Result<bool, SandboxStoreError> {
        legacy_proof_for_context(self.0, agent, row, session, snapshot).await
    }
}

// formal: core — Read the points without a preview budget. | agent_log_segments::active_proof::readback::compare_heads
async fn read_captured_points<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    captured: &CapturedLog<TransactionIdentity>,
    sequences: &[u64],
    session: &mut ClientSession,
    snapshot: bool,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    read_captured_points_budgeted(store, captured, sequences, session, snapshot, None).await
}

// formal: core — Supply the captured context and the original handles to the point reader. | agent_log_segments::active_proof::readback::compare_heads
async fn read_captured_points_budgeted<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    captured: &CapturedLog<TransactionIdentity>,
    sequences: &[u64],
    session: &mut ClientSession,
    snapshot: bool,
    budget: Option<&mut PreviewBudget<P>>,
) -> Result<Vec<AgentLogEntry>, TransactionLogError> {
    capture_point_context::read::<P>(
        &log_database(store),
        store.agents,
        store.agent_log,
        store.source_key_index,
        &LegacyPoint(store),
        PointContext {
            agent: &captured.agent,
            incarnation: &captured.incarnation,
            head: &captured.active_head,
            leaves: &captured.active_leaf_digests,
            format: captured.format,
        },
        sequences,
        session,
        snapshot,
        budget,
    )
    .await
}

// formal: core — Prove the legacy prefix before its source is captured on the same session. | MongoDB driver | A proof error stops the capture; an unproved prefix still permits the complete scan. | agent_log_storage::legacy_proof::rules::prefix_admission
async fn capture_legacy_log<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    context: SourceContext<TransactionIdentity>,
    snapshot: bool,
    caller: ScanCaller,
) -> Result<CapturedLog<TransactionIdentity>, TransactionLogError> {
    legacy_proof_for_context(store, agent, row, session, snapshot).await?;
    let captured = capture_legacy::read::<P, _>(store.agent_log, agent, session, snapshot, || {
        store.begin_scan(caller)
    })
    .await?;
    Ok(CapturedLog {
        agent: agent.clone(),
        format: CapturedFormat::Legacy,
        incarnation: captured.incarnation,
        latest_entry: captured.latest_entry,
        projection: captured.projection,
        max_opened_generation: captured.max_opened_generation,
        max_retired_generation: captured.max_retired_generation,
        active_head: captured.active_head,
        active_leaf_digests: captured.active_leaf_digests,
        context,
    })
}

// formal: core — Prove the legacy prefix within the preview budget before its source is read. | MongoDB driver | Remember the reads used before the proof for the original preview limit. | agent_log_storage::legacy_proof::rules::prefix_admission
async fn preview_legacy_log<A: Sync, P: ReadPort>(
    store: AgentLogs<'_, A, P>,
    agent: &Agent,
    row: &Document,
    session: &mut ClientSession,
    budget: &mut PreviewBudget<P>,
) -> Result<AgentReplyPreview, TransactionLogError> {
    let before_proof = budget.reads;
    preview_legacy_proof(store, agent, row, session, budget).await?;
    capture_legacy::preview::<P>(store.agent_log, agent, session, budget, before_proof).await
}
