use super::super::{
    sandbox_events::TransactionEventError,
    sandbox_mongo::{
        commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
        TRANSACTION_ATTEMPTS,
    },
};
use super::{
    records::{ResourceSnapshot, Stream},
    *,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::{
    allocated_capture::{self, CaptureParent, CaptureRequest},
    allocated_capture_rules::{capture_resource_fields, CaptureHome, CaptureParentFields},
    allocated_delivery::{self, AllocatedDeliverySource},
    allocated_inventory::{self, InventoryCheckpoint, InventoryRequest},
    allocated_producer,
    allocated_project::{self, ProjectCommit, ProjectError, ProjectionTransaction},
    allocated_projection::{run_allocated_projection, AllocatedProjectionSource},
    completeness_delivery_storage::CompletenessStorage,
};
use layer2_core::{
    sandbox::Sandbox,
    sandbox_usage::{SandboxUsage, UsageEvent},
};
use mongodb::ClientSession;
use std::sync::Arc;
use tokio::{sync::watch, task::JoinHandle};

// The Usage projector uses the same retry budget as the CMA transaction opener.
const _: () = assert!(allocated_project::PROJECTION_ATTEMPTS == TRANSACTION_ATTEMPTS);

#[async_trait::async_trait]
impl ProjectionTransaction for CaptureStore {
    type FenceError = SandboxStoreError;

    // formal: no decision — Borrow the same client used by the capture store.
    fn client(&self) -> &Client {
        &self.client
    }

    // formal: core — Keep the capture store's majority collection options. | cma_kit_mongo::durability::rules::majority_collection_options
    fn collection(&self, name: &str) -> Collection<Document> {
        CaptureStore::collection(self, name)
    }

    // formal: core — Read the actual MongoDB error labels and code through the existing driver readers. | cma_kit_mongo::transactions::rules::failure_label
    fn retry_flags(&self, error: &mongodb::error::Error) -> (bool, bool) {
        let transient = is_transient(error);
        (transient, !transient && is_duplicate_key(error))
    }

    // formal: core — Open the existing guarded snapshot on the same MongoDB session. | cma_kit_mongo::session::start_snapshot_transaction
    async fn start(&self, session: &mut ClientSession) -> Result<(), mongodb::error::Error> {
        start_transaction(session).await
    }

    // formal: core — MongoDB abort is best effort through the original guarded session. | abort_guarded
    async fn abort(&self, session: &mut ClientSession) {
        let _ = session.abort_guarded().await;
    }

    // formal: core — Forward the guarded session outcome with the original retry or error. | cma_kit_mongo::transactions::rules::commit_step
    async fn commit(&self, session: &mut ClientSession) -> ProjectCommit<mongodb::error::Error> {
        match commit_transaction(session).await {
            CommitOutcome::Committed => ProjectCommit::Committed,
            CommitOutcome::Retry(_) => ProjectCommit::Retry,
            CommitOutcome::Unknown(error) | CommitOutcome::Failed(error) => {
                ProjectCommit::Failed(error)
            }
        }
    }

    // formal: core — Invoke the original completeness fence in the projection's session. | allocated_project_rules::projection_writes
    async fn fence(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
    ) -> Result<(), ProjectError<Self::FenceError>> {
        self.fence_completeness_source(session, stream)
            .await
            .map_err(|error| match error {
                TransactionEventError::Domain(error) => ProjectError::Fence(error),
                TransactionEventError::Driver(error) => ProjectError::Driver(error),
            })
    }
}

impl CaptureStore {
    // formal: core — Supply the original namespace and exact MongoDB duplicate-key classifier. | allocated_producer_rules::producer_bind_steps
    pub(super) async fn bind_producer(&self, destination: &str) -> Result<bool, SandboxStoreError> {
        allocated_producer::bind_producer(self, self.namespace(), destination, is_duplicate_key)
            .await
            .map_err(map_usage_transaction_error)
    }

    // formal: core — Use the original attempt limit, source key and clock, and preserve CMA's error values. | allocated_project_rules::projection_body_retry
    pub(crate) async fn project_one(&self, id: &str, now: u64) -> Result<bool, SandboxStoreError> {
        allocated_project::project_one(self, id, now)
            .await
            .map_err(map_usage_transaction_error)
    }
}

// formal: core — Retain the same typed driver and domain results after the guarded transaction. | allocated_project_rules::projection_finish
fn map_usage_transaction_error(error: ProjectError<SandboxStoreError>) -> SandboxStoreError {
    match error {
        ProjectError::Corrupt => corrupt(),
        ProjectError::BindingMissing => {
            SandboxStoreError::Unavailable("allocated usage binding evidence missing".into())
        }
        ProjectError::Conflict => SandboxStoreError::Conflict,
        ProjectError::Driver(error) => unavailable(error),
        ProjectError::Fence(error) => error,
    }
}

#[async_trait::async_trait]
impl InventoryCheckpoint for MongoSandboxStore {
    type Error = SandboxStoreError;

    // formal: no decision — Borrow the same Sandbox collection used by the inventory.
    fn sandboxes(&self) -> &Collection<Document> {
        &self.sandboxes
    }

    // formal: core — Use the existing checkpoint without forced recording in the inventory's session. | sandbox_usage::checkpoint::checkpoint
    async fn checkpoint(
        &self,
        session: &mut ClientSession,
        id: &str,
        at: &str,
    ) -> Result<(), ProjectError<Self::Error>> {
        super::super::sandbox_usage::checkpoint::checkpoint(self, session, id, at, false)
            .await
            .map_err(|error| match error {
                TransactionEventError::Domain(error) => ProjectError::Fence(error),
                TransactionEventError::Driver(error) => ProjectError::Driver(error),
            })
    }
}

impl CaptureStore {
    // formal: core — Supply the original namespace, issuer, clock and limit to the Usage baseline. | allocated_inventory_rules::inventory_page_limit
    pub(super) async fn baseline(
        &self,
        store: &MongoSandboxStore,
        at: &str,
        limit: usize,
    ) -> Result<(), SandboxStoreError> {
        allocated_inventory::baseline(
            self,
            store,
            &InventoryRequest {
                namespace: &self.config.namespace,
                issuer: &self.config.owner_issuer,
                at,
                limit,
            },
        )
        .await
        .map_err(map_usage_transaction_error)
    }
}

struct ProjectionSource {
    capture: CaptureStore,
    store: Arc<MongoSandboxStore>,
}

#[async_trait::async_trait]
impl AllocatedProjectionSource for ProjectionSource {
    type Error = SandboxStoreError;

    // formal: no decision — Provide the original majority-read capture collection.
    fn captures(&self) -> Collection<Document> {
        self.capture.collection(CAPTURES)
    }

    // formal: no decision — Forward the worker's clock and page limit to the existing inventory transaction.
    async fn baseline(&self, at: &str, limit: usize) -> Result<(), Self::Error> {
        self.capture.baseline(&self.store, at, limit).await
    }

    // formal: no decision — Forward the worker's captured ID and clock to the existing projector.
    async fn project(&self, capture: &str, now: u64) -> Result<bool, Self::Error> {
        self.capture.project_one(capture, now).await
    }
}

impl MongoSandboxStore {
    // formal: core — Start the Usage worker for the original optional capture handle. | allocated_projection_rules::projection_next_cursor
    pub(crate) fn spawn_usage_projection(
        self: &Arc<Self>,
        stop: watch::Receiver<bool>,
    ) -> Option<JoinHandle<()>> {
        self.usage_capture.clone().map(|capture| {
            tokio::spawn(run_allocated_projection(
                ProjectionSource {
                    capture,
                    store: self.clone(),
                },
                stop,
            ))
        })
    }
}

#[async_trait::async_trait]
impl CaptureParent for CaptureStore {
    // formal: core — Pass the proved identity fields through the original parent MongoDB fence and return its match count. | allocated_capture_rules::capture_parent_fields
    async fn fence_parent(
        &self,
        session: &mut ClientSession,
        fields: &CaptureParentFields<'_>,
    ) -> Result<u64, mongodb::error::Error> {
        let identity = doc! {"namespace":fields.namespace,"owner_issuer":fields.issuer};
        let changed = self
            .collection("sandboxes")
            .update_one(
                doc! {
                    "_id":fields.sandbox,"owner":fields.owner,
                    "$or":[{"usage_capture_identity_v1":{"$exists":false}},
                        {"usage_capture_identity_v1":&identity}],
                },
                doc! {"$inc":{"usage_capture_fence_v1":1_i64},
                "$set":{"usage_capture_identity_v1":identity}},
            )
            .session(&mut *session)
            .await?;
        Ok(changed.matched_count)
    }
}

impl CaptureStore {
    // formal: core — Record the original checkpoint source and current Sandbox snapshot in its existing session. | allocated_capture_rules::capture_link
    pub(in crate::store) async fn record(
        &self,
        session: &mut ClientSession,
        state: &SandboxUsage,
        event: &UsageEvent,
        sandbox: &Sandbox,
    ) -> Result<(), TransactionEventError> {
        allocated_capture::record(
            self,
            session,
            &CaptureRequest {
                namespace: &self.config.namespace,
                owner_issuer: &self.config.owner_issuer,
                state,
                event,
            },
            &|| resource_snapshot(sandbox),
        )
        .await
        .map_err(|error| match error {
            ProjectError::Driver(error) => TransactionEventError::Driver(error),
            error => TransactionEventError::Domain(map_usage_transaction_error(error)),
        })
    }
}

// formal: core — Project the actual runtime and home fields into the proved resource selection. | allocated_capture_rules::capture_resource_fields
pub(super) fn resource_snapshot(sandbox: &Sandbox) -> ResourceSnapshot {
    let fields = capture_resource_fields(
        sandbox
            .runtime
            .as_ref()
            .map(|runtime| (runtime.runtime_id.as_str(), runtime.provision_generation)),
        sandbox.lifecycle.home.as_ref().map(|home| CaptureHome {
            released: home.released,
            receipt: home.receipt.as_ref().map(|receipt| {
                (
                    receipt.volume_id.as_str(),
                    receipt.storage_generation.as_str(),
                )
            }),
        }),
    );
    ResourceSnapshot {
        runtime_id: fields.runtime_id.map(str::to_owned),
        runtime_generation: fields.runtime_generation,
        home_id: fields.home_id.map(str::to_owned),
        home_generation: fields.home_generation.map(str::to_owned),
    }
}

#[async_trait::async_trait]
impl AllocatedDeliverySource for CaptureStore {
    // formal: core — Use the existing exact MongoDB error classification. | cma_kit_mongo::transactions::rules::failure_label
    fn duplicate_key(&self, error: &mongodb::error::Error) -> bool {
        is_duplicate_key(error)
    }

    // formal: core — Read the actual measured page through the current inventory adapter. | measured_delivery_plan::measured_delivery_stream
    async fn measured_page(&self, after: &str) -> Result<Vec<String>, Self::FenceError> {
        self.measured_delivery_page(after).await
    }
}

impl MongoSandboxStore {
    // formal: no decision — Borrow the current capture handle.
    pub(crate) fn usage_capture_store(&self) -> Option<CaptureStore> {
        self.usage_capture.clone()
    }
}

impl CaptureStore {
    // formal: core — Read and merge both pages at the original cursor. | allocated_delivery_rules::delivery_sorted_streams
    pub(crate) async fn export_streams(
        &self,
        after: &str,
    ) -> Result<Vec<String>, SandboxStoreError> {
        allocated_delivery::export_streams(self, self.namespace(), after)
            .await
            .map_err(map_usage_transaction_error)
    }

    // formal: core — Read the durable producer binding. | allocated_producer_rules::producer_readback
    pub(crate) async fn producer_blocked(
        &self,
        destination: &str,
    ) -> Result<bool, SandboxStoreError> {
        self.bind_producer(destination).await
    }

    // formal: core — Use the existing driver with the original stream and destination. | allocated_delivery_rules::delivery_claim_generation
    pub(crate) async fn claim_delivery(
        &self,
        stream: &str,
        destination: &str,
    ) -> Result<Option<DeliveryAttempt>, SandboxStoreError> {
        allocated_delivery::claim_delivery(self, self.namespace(), stream, destination)
            .await
            .map_err(map_usage_transaction_error)
    }

    // formal: core — Apply the existing fenced write using the actual attempt and outcome. | allocated_delivery_rules::delivery_finish
    pub(crate) async fn finish_delivery(
        &self,
        attempt: &DeliveryAttempt,
        outcome: DeliveryOutcome,
    ) -> Result<bool, SandboxStoreError> {
        allocated_delivery::finish_delivery(self, self.namespace(), attempt, outcome)
            .await
            .map_err(map_usage_transaction_error)
    }

    // formal: core — Read the same retained event at the checked sequence. | allocated_stream_records::number
    pub(crate) async fn event_digest(
        &self,
        stream: &str,
        sequence: u64,
    ) -> Result<Option<String>, SandboxStoreError> {
        allocated_delivery::event_digest(self, stream, sequence)
            .await
            .map_err(map_usage_transaction_error)
    }
}

impl CaptureStore {
    // formal: core — Pass the existing switch, namespace and caller cursor. | completeness_delivery_rules::completeness_delivery_page
    pub(crate) async fn completeness_delivery_page(
        &self,
        after: &str,
    ) -> Result<Vec<String>, SandboxStoreError> {
        CompletenessStorage::new(self, self.namespace())
            .delivery_page(self.completeness_enabled(), after)
            .await
            .map_err(map_usage_transaction_error)
    }

    // formal: core — Supply the original statement ID and destination to the verified custody path. | completeness_delivery::frozen_statement
    pub(crate) async fn claim_completeness(
        &self,
        id: &str,
        destination: &str,
    ) -> Result<Option<CompletenessAttempt>, SandboxStoreError> {
        CompletenessStorage::new(self, self.namespace()).claim(id, destination)
            .await
            .map_err(map_usage_transaction_error)
    }

    // formal: core — Use the caller's clock for the same guarded claim. | completeness_delivery::claim_statement_guard
    pub(super) async fn claim_completeness_at(
        &self,
        id: &str,
        destination: &str,
        now: mongodb::bson::DateTime,
    ) -> Result<Option<CompletenessAttempt>, SandboxStoreError> {
        CompletenessStorage::new(self, self.namespace())
            .claim_at(id, destination, now)
            .await
            .map_err(map_usage_transaction_error)
    }

    // formal: core — Forward the exact attempt and outcome to the fenced finish. | completeness_delivery_rules::completeness_delivery_finish
    pub(crate) async fn finish_completeness(
        &self,
        attempt: &CompletenessAttempt,
        result: CompletenessResult,
    ) -> Result<(), SandboxStoreError> {
        CompletenessStorage::new(self, self.namespace()).finish(attempt, result)
            .await
            .map_err(map_usage_transaction_error)
    }
}

impl CaptureStore {
    // formal: no decision — Borrow the existing completeness configuration switch.
    pub(crate) fn completeness_enabled(&self) -> bool {
        self.config.completeness_enabled
    }

    // formal: core — Use the existing collection and fence coordinates in the caller's session. | completeness_backfill_rules::backfill_fence_coordinates
    pub(super) async fn fence_completeness_source(
        &self,
        session: &mut ClientSession,
        stream: &Stream,
    ) -> Result<(), TransactionEventError> {
        CompletenessStorage::new(self, self.namespace())
            .fence_completeness_source(session, stream, self.completeness_enabled())
            .await
            .map_err(map_usage_session_error)
    }

    // formal: core — Preserve the live switch and exact original page cursor. | completeness_backfill_rules::backfill_source_page
    pub(crate) async fn completeness_source_page(
        &self,
        after: &str,
    ) -> Result<Vec<String>, SandboxStoreError> {
        CompletenessStorage::new(self, self.namespace())
            .completeness_source_page(self.completeness_enabled(), after)
            .await
            .map_err(map_usage_transaction_error)
    }

    // formal: core — Publish only the verified closed prefix for the original stream. | completeness_prefix::closed_minute
    pub(crate) async fn backfill_completeness(&self, stream: &str) -> Result<bool, SandboxStoreError> {
        CompletenessStorage::new(self, self.namespace())
            .backfill_completeness(self.completeness_enabled(), stream)
            .await
            .map_err(map_usage_transaction_error)
    }

    // formal: core — Borrow the original stream, basis and window coordinates in the same session. | completeness_publication_rules::completeness_retained_digest
    pub(super) async fn retained_statement(
        &self,
        session: &mut ClientSession,
        source: &str,
        minute: u64,
        basis: cma_usage::completeness_contract::Basis,
    ) -> Result<Option<cma_usage::completeness_contract::Statement>, TransactionEventError> {
        CompletenessStorage::new(self, self.namespace())
            .retained_statement(session, source, minute, basis)
            .await
            .map_err(map_usage_session_error)
    }

    // formal: core — Stage the original statement and its verified predecessor in the same session. | completeness_publication_rules::completeness_stage_head
    pub(super) async fn stage_statement(
        &self,
        session: &mut ClientSession,
        source: &str,
        minute: u64,
        statement: cma_usage::completeness_contract::Statement,
    ) -> Result<MinuteOutcome, TransactionEventError> {
        CompletenessStorage::new(self, self.namespace())
            .stage_statement(session, source, minute, statement)
            .await
            .map_err(map_usage_session_error)
    }

    // formal: core — Use the original outcome and collection owner inside the caller's session. | completeness_outcomes::outcome_write
    pub(super) async fn record_outcome(
        &self,
        session: &mut ClientSession,
        source: &str,
        minute: u64,
        basis: cma_usage::completeness_contract::Basis,
        outcome: MinuteOutcome,
    ) -> Result<(), TransactionEventError> {
        CompletenessStorage::new(self, self.namespace())
            .record_outcome(session, source, minute, basis, outcome)
            .await
            .map_err(map_usage_session_error)
    }
}

// formal: core — Keep the existing domain and MongoDB driver distinction at the caller's transaction boundary. | allocated_project_rules::projection_body_retry
fn map_usage_session_error(error: ProjectError<SandboxStoreError>) -> TransactionEventError {
    match error {
        ProjectError::Driver(error) => TransactionEventError::Driver(error),
        other => TransactionEventError::Domain(map_usage_transaction_error(other)),
    }
}
