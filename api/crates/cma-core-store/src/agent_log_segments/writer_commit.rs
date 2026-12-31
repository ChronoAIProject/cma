//! Frozen caller-owned publication transaction boundary.
//!
//! Preparation validates the exclusive captured transaction proof. Persistence
//! consumes only an opaque plan bound to that same scope and database, and never
//! commits or retries the caller's transaction.
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogEntry};
use mongodb::{
    bson::{Binary, Document, RawDocumentBuf},
    Namespace,
};

use super::{
    active_proof::ActiveProof,
    capture::{CaptureScope, CaptureStore, CapturedLog},
    publication::{Publication, PublicationIdentity},
    telemetry::{self, Phase},
    writer_admission::Admission,
    writer_bootstrap::BootstrapPlan,
    writer_gate::slots::Permit,
    writer_plan::{AppendCapacity, EncodedBatch, PublicationPlan, SourceFormat},
    writer_projection::ProjectionDelta,
    writer_transactions::WriterTransactions,
    Head, TransactionLogError,
};

mod existing;
#[doc(hidden)]
pub mod fields;
#[doc(hidden)]
pub mod output;
#[doc(hidden)]
pub mod output_rules;
mod persistence;
mod planning;
#[doc(hidden)]
pub mod rules;
pub use existing::{publish_captured, publish_existing, publish_prepared, Recorded};
pub(super) use output::{stored_tool, supplied_tool};
#[doc(hidden)]
#[doc(hidden)]
pub use persistence::envelope_fields;
pub use planning::certify_turn;
pub(super) use planning::{captured_turn, stored_admission};

/// The application's guarded transactions and its own encoding of an Agent row.
pub trait PublicationStore: CaptureStore {
    type Transactions: WriterTransactions;

    /// The stored fields of one Agent without its identity, sequence and schema version.
    fn replacement_fields(agent: &Agent) -> Result<Document, SandboxStoreError>;
}

/// The caller's ordered batch. Its owner checks every count and classifies each error.
pub trait PublicationBatch {
    /// Insert one encoded log row with exactly its bytes.
    fn insert_row(
        &mut self,
        rows: Namespace,
        row: &RawDocumentBuf,
    ) -> Result<(), TransactionLogError>;
    fn insert(&mut self, rows: Namespace, document: Document);
    /// Update exactly one existing row.
    fn update(&mut self, rows: Namespace, filter: Document, update: Document);
    /// Replace exactly one existing row.
    fn replace(&mut self, rows: Namespace, filter: Document, document: Document);
    /// Replace the proof of an earlier revision, or insert the first one.
    fn put_proof(&mut self, rows: Namespace, filter: Document, document: Document);
}

pub struct PublicationInput<'a> {
    pub operation: &'a PublicationIdentity,
    pub current: &'a Agent,
    pub next: &'a Agent,
    pub logs: &'a [AgentLogEntry],
    pub capacity: AppendCapacity,
    pub result_digest: Binary,
}

pub struct AggregateUpdate {
    /// Existing validated domain/lease predicate; publication adds source guards.
    pub filter: Document,
    /// The replacement fields of the next Agent plus caller-owned checkpoint/domain fields.
    /// Omit segment/schema/integrity fields; publication owns those and last_seq.
    pub fields: Document,
}

pub struct PreparedPublication<I> {
    transaction: I,
    database: String,
    current: Agent,
    next: Agent,
    source: SourceFormat,
    before: Head,
    batch: EncodedBatch,
    plan: PublicationPlan,
    active_proof: Option<ActiveProof>,
    delta: ProjectionDelta,
    evidence: Vec<planning::EvidenceWrite>,
    receipt: Publication,
    admission: Option<Admission>,
    permit: Option<Permit>,
}

/// Pure preparation in the caller's existing snapshot/majority transaction.
/// Reject an unavailable or stale source proof before any database operation.
// formal: core — Refuse the capture of another database or transaction before any read. | Process clock and metrics facade | Observe the preparation and return its result unchanged. The plan names its own rules. | agent_log_segments::capture::rules::database_matches
pub async fn prepare<S: PublicationStore>(
    store: &S,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
    captured: &CapturedLog<S::Identity>,
    input: PublicationInput<'_>,
    bootstrap: Option<&BootstrapPlan>,
    admission: Option<&Admission>,
) -> Result<PreparedPublication<S::Identity>, TransactionLogError> {
    captured.validate_transaction(store, scope)?;
    telemetry::source(captured.active_head());
    let mut phase = Phase::new("prepare", false);
    let result = Box::pin(planning::assemble(
        store, scope, captured, input, bootstrap, admission,
    ))
    .await;
    phase.finish(&result);
    result
}

/// Own the single Agent CAS and all log/projection/receipt writes in the caller's
/// transaction. The caller must abort that transaction on any helper error.
// formal: core — Name how the writes of the prepared publication ended. | Process clock and metrics facade | Forward the writes and return their result unchanged. They name their own rules. | agent_log_segments::telemetry::rules::work_outcome
pub async fn persist<S: PublicationStore>(
    store: &S,
    scope: &mut impl CaptureScope<Identity = S::Identity>,
    prepared: PreparedPublication<S::Identity>,
    aggregate: AggregateUpdate,
) -> Result<Publication, TransactionLogError> {
    let mut phase = Phase::new("persist", prepared.plan.seal.is_some());
    let result = Box::pin(persistence::persist(store, scope, prepared, aggregate)).await;
    phase.finish(&result);
    result
}

/// Queue the single Agent CAS and all segmented log/head/projection/proof/receipt
/// writes onto the caller's ordered batch.
// formal: core — Queue the writes of the prepared publication on the caller's batch. | agent_log_segments::writer_commit::fields::queues_writes
pub fn plan_persist_writes<S: PublicationStore>(
    store: &S,
    scope: &impl CaptureScope<Identity = S::Identity>,
    prepared: PreparedPublication<S::Identity>,
    aggregate: AggregateUpdate,
    batch: &mut impl PublicationBatch,
) -> Result<Publication, TransactionLogError> {
    persistence::plan_persist_writes(store, scope, prepared, aggregate, batch)
}
