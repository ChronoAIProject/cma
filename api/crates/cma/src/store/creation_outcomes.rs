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
    options::ReturnDocument,
    ClientSession, Collection, Database,
};
use serde::{Deserialize, Serialize};

use super::{durability::majority_collection, sandbox_mongo as transaction, schema};
use crate::{config::CreationOutcomesConfig, store::transaction_terminal::GuardedTerminal};

mod coverage;
mod legacy;
pub(super) mod publication;
mod reads;
mod validation;
pub(super) use publication::{
    cancel_with_operation, cancellation_committed, failure_update, link_operation, publish_sandbox,
    refuse_with_operation, write_claimed_outcome,
};

pub(super) use crate::agent_lifecycle::TerminalReceipt;

pub(super) use cma_core_store::creation_startup::COLLECTION;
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

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(rename = "_id")]
    record_id: String,
    #[serde(rename = "document_schema_version")]
    version: i64,
    owner: String,
    deployment: String,
    operation: Operation,
    epoch: String,
    day: i64,
    identity: String,
    generation: String,
    lease_until: DateTime,
    #[serde(skip_serializing_if = "Option::is_none")]
    operation_id: Option<String>,
    state: Evidence,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Evidence {
    Pending,
    Created { sandbox_id: String },
    Refused { code: RefusalCode },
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

    async fn read_record(
        records: &Collection<Document>,
        identity: &Identity<'_>,
        session: &mut ClientSession,
    ) -> Result<Option<Record>, StatusCode> {
        let row = records
            .find_one(doc! {
                "_id": record_id(identity), "owner": identity.owner.as_str(),
            })
            .max_time(IO_BUDGET)
            .session(session)
            .await
            .map_err(unavailable)?;
        let Some(row) = row else { return Ok(None) };
        let row: Record = mongodb::bson::deserialize_from_document(row).map_err(unavailable)?;
        let period = identity
            .period()
            .map_err(identity_error)?
            .ok_or(StatusCode::CONFLICT)?;
        if row.version != VERSION
            || row.deployment != identity.deployment
            || row.operation != identity.operation
            || row.epoch != period.epoch
            || row.day != period.day
            || !contract::lower_hex(&row.generation, 32)
            || row
                .operation_id
                .as_ref()
                .is_some_and(|id| !contract::lower_hex(id, 32))
        {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        if row.identity != identity.digest() {
            return Err(StatusCode::CONFLICT);
        }
        Ok(Some(row))
    }

    async fn begin_transaction(
        &self,
        identity: &Identity<'_>,
        session: &mut ClientSession,
    ) -> Result<Begin, StartError> {
        let period = identity
            .period()
            .map_err(identity_error)?
            .ok_or(StatusCode::BAD_REQUEST)?;
        if period.epoch != self.config.epoch {
            return Ok(Begin::Closed);
        }
        if let Some(row) = Self::read_record(&self.records, identity, session).await? {
            return Ok(Begin::Existing {
                operation_id: row.operation_id,
                cached_response: None,
            });
        }
        if super::account_deletions::fence_subject_in_session(
            &self.database,
            identity.owner,
            session,
        )
        .await?
        {
            return Err(StatusCode::FORBIDDEN.into());
        }
        if !reads::owner_day_covered(&self.database, identity.owner, period.day, session).await? {
            return Ok(Begin::Closed);
        }
        let Some(clock) = self.admit_day(period.day, session).await? else {
            return Ok(Begin::Closed);
        };
        let record_id = record_id(identity);
        // The elected proof stores its generation once. Use the admission
        // clock from the same transaction to separate successive incarnations.
        let generation = contract::hash_fields(&[
            "cma-creation-generation-v1",
            &record_id,
            &clock.timestamp_millis().to_string(),
        ])[..32]
            .to_owned();
        let result = CreationFence {
            record_id: record_id.clone(),
            generation: generation.clone(),
            epoch: period.epoch.to_owned(),
            lifecycle_lease: None,
        };
        let lease_until = DateTime::from_millis(clock.timestamp_millis() + 120_000);
        self.records
            .insert_one(
                mongodb::bson::serialize_to_document(&Record {
                    record_id,
                    version: VERSION,
                    owner: identity.owner.to_string(),
                    deployment: self.config.deployment.clone(),
                    operation: identity.operation,
                    epoch: period.epoch.to_owned(),
                    day: period.day,
                    identity: identity.digest(),
                    generation,
                    lease_until,
                    operation_id: None,
                    state: Evidence::Pending,
                })
                .map_err(unavailable)?,
            )
            .session(session)
            .await?;
        Ok(Begin::Acquired(result))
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
            outcome = reads::outcome_name(&result),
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
        use super::agent_lifecycle_operations::{LifecycleRecord, COLLECTION as OPERATIONS};
        use crate::agent_lifecycle::payload_digest;

        if identity.operation != Operation::AgentBootstrap
            || identity.deployment != self.deployment()
        {
            return Ok(false);
        }
        let id = record_id(identity);
        let Some(raw) = self
            .records
            .find_one(doc! {
                "_id": &id, "owner": identity.owner.as_str(), "deployment": identity.deployment,
                "operation": "agent_bootstrap", "document_schema_version": VERSION,
            })
            .max_time(IO_BUDGET)
            .await
            .map_err(unavailable)?
        else {
            return Ok(false);
        };
        let proof: Record = mongodb::bson::deserialize_from_document(raw).map_err(unavailable)?;
        let Some(operation_id) = proof.operation_id.as_deref() else {
            return Ok(false);
        };
        let operations = majority_collection::<LifecycleRecord>(&self.database, OPERATIONS);
        let Some(operation) = operations
            .find_one(doc! {
                "_id": operation_id, "owner": identity.owner.as_str(), "key": identity.key,
                "document_schema_version": VERSION,
            })
            .max_time(IO_BUDGET)
            .await
            .map_err(unavailable)?
        else {
            return Ok(false);
        };
        let (Some(wire), Some(fence)) = (&operation.creation_wire, &operation.creation_fence)
        else {
            return Ok(false);
        };
        let original = Identity {
            wire_digest: &wire.digest,
            ..*identity
        };
        let trusted = wire.deployment == identity.deployment
            && fence.record_id == id
            && fence.generation == proof.generation
            && fence.epoch == proof.epoch
            && contract::lower_hex(&proof.generation, 32)
            && contract::lower_hex(operation_id, 32)
            && original.period().is_ok_and(|period| {
                period.is_some_and(|period| period.epoch == proof.epoch && period.day == proof.day)
            })
            && original.digest() == proof.identity;
        if !trusted {
            return Ok(false);
        }
        Ok(
            payload_digest(&operation.input.request).map_err(unavailable)?
                != payload_digest(request).map_err(unavailable)?,
        )
    }

    async fn begin(&self, identity: &Identity<'_>) -> Result<Begin, StatusCode> {
        for _ in 0..4 {
            let mut session = self
                .database
                .client()
                .start_session()
                .await
                .map_err(unavailable)?;
            transaction::start_transaction(&mut session)
                .await
                .map_err(unavailable)?;
            let result = match self.begin_transaction(identity, &mut session).await {
                Ok(result) => result,
                Err(StartError::Driver(error)) if transaction::is_transient(&error) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    continue;
                }
                Err(error) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Err(error.status());
                }
            };
            match transaction::commit_transaction(&mut session).await {
                transaction::CommitOutcome::Committed => {
                    return self.recover_cached(identity, result).await;
                }
                transaction::CommitOutcome::Retry(_) => {}
                // Never give an execution permit after an ambiguous acknowledgement.
                transaction::CommitOutcome::Unknown(_) | transaction::CommitOutcome::Failed(_) => {
                    return Err(StatusCode::SERVICE_UNAVAILABLE)
                }
            }
        }
        Err(StatusCode::SERVICE_UNAVAILABLE)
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

enum StartError {
    Http(StatusCode),
    Driver(mongodb::error::Error),
}

impl From<StatusCode> for StartError {
    fn from(status: StatusCode) -> Self {
        Self::Http(status)
    }
}
impl From<mongodb::error::Error> for StartError {
    fn from(error: mongodb::error::Error) -> Self {
        Self::Driver(error)
    }
}
impl StartError {
    fn status(self) -> StatusCode {
        match self {
            Self::Http(status) => status,
            Self::Driver(error) => unavailable(error),
        }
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

fn identity_error(error: contract::IdentityError) -> StatusCode {
    match error {
        contract::IdentityError::Invalid => StatusCode::BAD_REQUEST,
        contract::IdentityError::Mismatch => StatusCode::CONFLICT,
    }
}

fn unavailable<E>(_: E) -> StatusCode {
    StatusCode::SERVICE_UNAVAILABLE
}

fn driver(_: mongodb::error::Error) -> StoreError {
    StoreError::Unavailable("Sandbox creation evidence store is unavailable".into())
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
