//! Durable creation evidence and the write fence shared with Sandbox admission.

use std::time::Duration;

use axum::http::StatusCode;
use layer1_public::rest::creation_outcomes::{
    self as contract, Backend, Begin, Identity, LookupRequest, Operation, Outcome, RefusalCode,
    ValidationRefusal,
};
use layer1_public::rest::AgentLifecycleCreateRequest;
use layer2_core::{sandbox::store::CreationFence, StoreError, SubjectId};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    ClientSession, Collection, Database,
};

use super::schema;
#[cfg(test)]
use super::{durability::majority_collection, sandbox_mongo as transaction};
use crate::config::CreationOutcomesConfig;

mod coverage_adapter;
mod legacy_adapter;
pub(super) mod publication;
mod request_adapter;
pub(super) use publication::{
    cancel_with_operation, cancellation_committed, failure_update, link_operation, publish_sandbox,
    refuse_with_operation, write_claimed_outcome,
};

pub(super) use crate::agent_lifecycle::TerminalReceipt;

use cma_core_store::creation_publication::evidence_unavailable as driver;
pub(super) use cma_core_store::creation_startup::COLLECTION;
#[cfg(test)]
const VERSION: i64 = schema::DOCUMENT_SCHEMA_VERSION;
const IO_BUDGET: Duration = Duration::from_millis(750);

#[derive(Clone)]
pub(crate) struct CreationOutcomes {
    database: Database,
    config: CreationOutcomesConfig,
    records: Collection<Document>,
    coverage_held: bool,
    pending_coverage_hold: bool,
    contain_documents: bool,
}

impl CreationOutcomes {
    #[cfg(test)]
    pub(crate) async fn open(
        database: Database,
        config: CreationOutcomesConfig,
    ) -> Result<Self, StoreError> {
        Self::prepare_schema(&database).await?;
        Self::open_with_containment(database, config, false).await
    }

    pub(in crate::store) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
        cma_core_store::creation_startup::prepare_schema(
            database,
            schema::ensure_collections,
            schema::startup_indexes,
            driver,
        )
        .await
    }

    fn handles(
        database: Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Self {
        let records = cma_core_store::creation_startup::records(&database);
        Self {
            database,
            config,
            records,
            coverage_held: false,
            pending_coverage_hold: false,
            contain_documents,
        }
    }

    pub(in crate::store) async fn prepare_coverage(
        db: &Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Result<(), StoreError> {
        let store = Self::handles(db.clone(), config, contain_documents);
        store.initialize_coverage(contain_documents).await?;
        Ok(())
    }

    pub(in crate::store) async fn coverage_prepared(
        db: &Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Result<bool, StoreError> {
        let store = Self::handles(db.clone(), config, contain_documents);
        Ok(cma_core_store::creation_startup::coverage_prepared(
            store.read_coverage_health(contain_documents).await?,
        ))
    }

    pub(in crate::store) async fn open_existing(
        database: Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Result<Self, StoreError> {
        let mut store = Self::handles(database, config, contain_documents);
        let coverage = cma_core_store::creation_startup::startup_coverage(
            store.read_coverage_health(contain_documents).await?,
        )?;
        store.coverage_held = coverage.held;
        store.pending_coverage_hold = coverage.pending_hold;
        Ok(store)
    }

    #[cfg(test)]
    pub(crate) async fn open_with_containment(
        database: Database,
        config: CreationOutcomesConfig,
        contain_documents: bool,
    ) -> Result<Self, StoreError> {
        let mut store = Self::handles(database, config, contain_documents);
        store.coverage_held = !store.initialize_coverage(contain_documents).await?;
        tracing::info!(
            terminal_settlement_enabled = store.config.terminal_settlement,
            coverage_held = store.coverage_held,
            "Sandbox creation outcome store initialized"
        );
        Ok(store)
    }

    fn expiry_recovery(&self) -> cma_core_store::creation_expiry::CreationRecovery<'_> {
        cma_core_store::creation_expiry::CreationRecovery {
            database: &self.database,
            records: &self.records,
            deployment: &self.config.deployment,
            epoch: &self.config.epoch,
            terminal_settlement: self.config.terminal_settlement,
            io_budget: IO_BUDGET,
            driver_error: driver,
        }
    }

    async fn settle_failed_linked(&self, after: &mut Option<String>) -> Result<(), StoreError> {
        self.expiry_recovery()
            .settle_failed_linked(
                after,
                super::agent_lifecycle_operations::COLLECTION,
                publication::recover_failed_operation,
                publication::operation_id_sha256,
            )
            .await
    }

    async fn settle_expired_unlinked(&self) -> Result<(), StoreError> {
        self.expiry_recovery()
            .settle_expired_unlinked(RefusalCode::CreationExpired.code())
            .await
    }
}

#[async_trait::async_trait]
impl Backend for CreationOutcomes {
    fn deployment(&self) -> &str {
        &self.config.deployment
    }

    fn terminal_settlement_enabled(&self) -> bool {
        self.config.terminal_settlement
    }

    fn validation_settlement_enabled(&self) -> bool {
        self.config.terminal_settlement && self.config.validation_settlement
    }

    async fn refuse_validation(
        &self,
        identity: &Identity<'_>,
        refusal: ValidationRefusal,
    ) -> Result<(), StatusCode> {
        self.settle_validation(identity, refusal).await
    }

    async fn lookup(
        &self,
        identity: &Identity<'_>,
        query: &LookupRequest,
    ) -> Result<Outcome, StatusCode> {
        let start = std::time::Instant::now();
        let result = self.resolve(identity, query).await;
        let unknown_reason = match &result {
            Ok(Outcome::Unknown { reason }) => Some(reason),
            _ => None,
        };
        tracing::debug!(
            creation_proof = %record_id(identity),
            operation = ?identity.operation,
            outcome = request_adapter::outcome_name(&result),
            ?unknown_reason,
            elapsed_ms = start.elapsed().as_millis(),
            "Sandbox creation lookup"
        );
        result
    }

    async fn admitted_bootstrap_key_has_different_payload(
        &self,
        identity: &Identity<'_>,
        request: &AgentLifecycleCreateRequest,
    ) -> Result<bool, StatusCode> {
        self.admitted_payload_differs(identity, request).await
    }

    async fn begin(&self, identity: &Identity<'_>) -> Result<Begin, StatusCode> {
        self.start(identity).await
    }

    async fn refuse_direct(
        &self,
        owner: &SubjectId,
        fence: &CreationFence,
        code: RefusalCode,
    ) -> Result<bool, StatusCode> {
        publication::refuse_direct(&self.database, owner, fence, code)
            .await
            .map_err(unavailable)
    }
}

fn record_id(identity: &Identity<'_>) -> String {
    contract::hash_fields(&[
        "cma-creation-record-v1",
        identity.deployment,
        identity.owner.as_str(),
        identity.operation.path(),
        identity.key,
    ])
}

fn unavailable<E>(_: E) -> StatusCode {
    StatusCode::SERVICE_UNAVAILABLE
}

#[cfg(test)]
async fn sandbox_store(store: &CreationOutcomes) -> super::MongoSandboxStore {
    let mut sandboxes =
        super::MongoSandboxStore::open(store.database.client(), store.database.name())
            .await
            .unwrap();
    sandboxes.creation_writer_epoch = Some(store.config.epoch.clone());
    sandboxes
}

#[cfg(test)]
fn admission(
    id: &str,
    origin: layer2_core::sandbox::SandboxOrigin,
    limit: u16,
) -> layer2_core::sandbox::store::SandboxAdmission {
    use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName};
    let mut candidate = super::sandbox_admission_mongo_integration_tests::sandbox(id, "unused");
    candidate.origin = origin;
    let name = SandboxAdmissionName::Allocate(candidate.name.clone());
    SandboxAdmission::new(candidate, name, limit, layer2_core::now_rfc3339()).unwrap()
}

#[cfg(test)]
pub(super) use publication::routes;

#[cfg(test)]
pub(super) async fn routes_with_db(
    store: &CreationOutcomes,
    database: &Database,
) -> publication::TestRoutes {
    let mut operations = super::MongoAgentLifecycleStore::open(database)
        .await
        .unwrap();
    operations.creation_writer_epoch = Some(store.config.epoch.clone());
    operations.creation_terminal_settlement_enabled = store.config.terminal_settlement;
    let operations = std::sync::Arc::new(operations);
    let (routes, slots) =
        crate::agent_lifecycle::creation_test_router(&store.database, operations.clone()).await;
    let backend: std::sync::Arc<dyn Backend> = std::sync::Arc::new(store.clone());
    (routes.layer(axum::Extension(backend)), operations, slots)
}

#[cfg(test)]
mod mongo_tests;
