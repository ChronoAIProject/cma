use super::super::{
    sandbox_events::TransactionEventError,
    sandbox_mongo::{
        commit_transaction, is_duplicate_key, is_transient, start_transaction, CommitOutcome,
        TRANSACTION_ATTEMPTS,
    },
};
use super::{
    records::{encode, hash, number, Captured, ResourceSnapshot, Stream},
    *,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use cma_usage::{
    allocated_inventory::{self, InventoryCheckpoint, InventoryRequest},
    allocated_project::{self, ProjectCommit, ProjectError, ProjectionTransaction},
    allocated_projection::{run_allocated_projection, AllocatedProjectionSource},
    allocated_stream_records::{load_allocated_stream, AllocatedStreamStoreError},
    allocated_stream_rules::allocated_resource_receipt,
};
use layer2_core::{
    operation_keys::DeterministicKeyTree,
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

impl CaptureStore {
    pub(in crate::store) async fn record(
        &self,
        session: &mut ClientSession,
        state: &SandboxUsage,
        event: &UsageEvent,
        sandbox: &layer2_core::sandbox::Sandbox,
    ) -> Result<(), TransactionEventError> {
        use TransactionEventError::{Domain, Driver};
        layer2_core::sandbox_usage_evidence::project(event, event.started_at)
            .map_err(|_| Domain(corrupt()))?;
        let identity =
            doc! {"namespace":&self.config.namespace,"owner_issuer":&self.config.owner_issuer};
        let parent = self
            .collection("sandboxes")
            .update_one(
                doc! {
                    "_id":event.sandbox_id.as_str(), "owner":event.owner.as_str(),
                    "$or":[{"usage_capture_identity_v1":{"$exists":false}},
                        {"usage_capture_identity_v1":&identity}],
                },
                doc! {"$inc":{"usage_capture_fence_v1":1_i64},
                "$set":{"usage_capture_identity_v1":identity}},
            )
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        if parent.matched_count != 1 {
            return Err(Domain(corrupt()));
        }
        let (mut stream, fresh) = self.stream(session, state, event).await?;
        let capture = Captured {
            stream_id: stream.id.clone(),
            source: event.clone(),
            previous_revision: (!fresh).then_some(stream.last_revision),
            source_gap: !fresh
                && (stream.last_revision.checked_add(1) != Some(event.revision)
                    || stream.last_ended_at != event.started_at
                    || matches!(
                        event.kind,
                        layer2_core::sandbox_usage::UsageEventKind::Baseline
                    )),
            tracking_started_at: state.tracking_started_at,
            complete_lifecycle: state.complete_lifecycle,
            resource: stream.resource.clone(),
        };
        let bytes = serde_json::to_vec(&capture).map_err(|_| Domain(corrupt()))?;
        self.collection(CAPTURES)
            .insert_one(doc! {
                "_id":event.transaction_id(), "document_schema_version":1_i64,
                "stream_id":&stream.id, "sandbox_id":event.sandbox_id.as_str(),
                "owner":event.owner.as_str(), "revision":number(event.revision).map_err(Domain)?,
                "source_digest":hash(&bytes), "record":encode(&capture).map_err(Domain)?,
                "next_second":number(event.started_at).map_err(Domain)?, "complete":false,
            })
            .session(&mut *session)
            .await
            .map_err(Driver)?;
        stream.last_revision = event.revision;
        stream.last_ended_at = event.ended_at;
        stream.resource = resource_snapshot(sandbox);
        let document = records::stream_document(&stream).map_err(Domain)?;
        if fresh {
            self.collection(STREAMS)
                .insert_one(document)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
        } else {
            let updated = self
                .collection(STREAMS)
                .replace_one(doc! {"_id":&stream.id}, document)
                .session(&mut *session)
                .await
                .map_err(Driver)?;
            if updated.matched_count != 1 {
                return Err(Domain(corrupt()));
            }
        }
        self.fence_completeness_source(session, &stream).await?;
        Ok(())
    }

    // formal: core — Supply the original collection, transaction and deterministic ID derivation. | allocated_stream_records::load_allocated_stream
    async fn stream(
        &self,
        session: &mut ClientSession,
        state: &SandboxUsage,
        event: &UsageEvent,
    ) -> Result<(Stream, bool), TransactionEventError> {
        load_allocated_stream(
            &self.collection(STREAMS),
            session,
            &self.config.namespace,
            &self.config.owner_issuer,
            state,
            event,
            || {
                let identity = DeterministicKeyTree::new(
                    event.sandbox_id.as_str(),
                    &self.config.namespace,
                    state.created_at,
                );
                (
                    payload::billing_id(&identity, "allocated-stream", ""),
                    payload::billing_id(&identity, "allocated-source", ""),
                )
            },
        )
        .await
        .map_err(|error| match error {
            AllocatedStreamStoreError::Driver(error) => TransactionEventError::Driver(error),
            AllocatedStreamStoreError::Corrupt(_) => TransactionEventError::Domain(corrupt()),
        })
    }
}

// formal: core — Project Layer 2 fields after excluding a released home through the Usage rule. | allocated_stream_rules::allocated_resource_receipt
pub(super) fn resource_snapshot(sandbox: &Sandbox) -> ResourceSnapshot {
    let home = sandbox
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| allocated_resource_receipt(home.released, home.receipt.as_ref()));
    ResourceSnapshot {
        runtime_id: sandbox.runtime.as_ref().map(|r| r.runtime_id.clone()),
        runtime_generation: sandbox
            .runtime
            .as_ref()
            .and_then(|r| r.provision_generation),
        home_id: home.map(|h| h.volume_id.clone()),
        home_generation: home.map(|h| h.storage_generation.clone()),
    }
}
