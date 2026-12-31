//! Durable Launch aggregates, ordered events, and service handoffs.

use cma_trigger::{
    launch_store_documents as documents, launch_store_due as due, launch_store_indexes as indexes,
};
use layer2_core::ids::{LaunchId, PublicTriggerId, ServiceHandoffId, SubjectId};
use layer2_core::trigger_domain::{
    Launch, LaunchAdmission, LaunchAdmissionResult, LaunchCommit, LaunchEvent, LaunchPage,
    LaunchPageRequest, LaunchPlacementStats, LaunchStore, LaunchStoreError,
    ServiceConnectionHandoff, ServiceConnectionStore,
};
use layer2_core::StoreError;
use mongodb::bson::Document;
use mongodb::{Collection, Database, IndexModel};

use super::MongoTriggerDefinitionStore;
use crate::store::durability::majority_collection;

mod admission;
mod claims;
mod commits;
mod counters;
pub(in crate::store) use due::filter as due_filter;
mod handoffs;
pub(super) mod input_protocol;
mod queries;
use cma_trigger::launch_store_validation as validation;
mod visitor_quota {
    use super::{admission::AttemptError, Launch, LaunchCollections, LaunchStoreError, StoreError};
    use crate::store::settings_defaults::InitialSettings;
    use cma_trigger::visitor_quota::{self as quota, QuotaError};
    use layer2_core::SubjectId;
    use mongodb::ClientSession;

    pub(super) use quota::COLLECTION;

    pub(super) async fn ensure_indexes(data: &LaunchCollections) -> Result<(), StoreError> {
        crate::store::schema::startup_indexes(&data.visitor_days, [quota::expiry_index()])
            .await
            .map_err(|error| StoreError::Unavailable(format!("visitor quota index: {error}")))
    }

    pub(super) async fn admitted(
        data: &LaunchCollections,
        owner: &SubjectId,
        day: u64,
    ) -> Result<u32, LaunchStoreError> {
        quota::admitted(
            &data.visitor_days,
            owner,
            day,
            crate::store::schema::DOCUMENT_SCHEMA_VERSION,
        )
        .await
    }

    pub(super) async fn precheck(
        data: &LaunchCollections,
        launch: &Launch,
        initial: InitialSettings,
        session: &mut ClientSession,
    ) -> Result<(), AttemptError> {
        quota::precheck(
            &data.settings,
            &data.visitor_days,
            &data.launches,
            launch,
            |observed| {
                let settings = match observed {
                    Some(document) => crate::store::settings::read_settings(document)
                        .map_err(|error| LaunchStoreError::Corrupt(error.to_string()))?
                        .settings,
                    None => initial.platform(),
                };
                Ok(settings.limits.visitor_max_launches_per_day)
            },
            session,
        )
        .await
        .map_err(attempt_error)
    }

    pub(super) async fn prepare_with_limit(
        data: &LaunchCollections,
        launch: &Launch,
        limit: u32,
        session: &mut ClientSession,
    ) -> Result<Option<quota::Charge>, AttemptError> {
        quota::prepare_with_limit(&data.visitor_days, &data.launches, launch, limit, session)
            .await
            .map_err(attempt_error)
    }

    pub(super) async fn charge(
        data: &LaunchCollections,
        charge: Option<quota::Charge>,
        session: &mut ClientSession,
    ) -> Result<(), AttemptError> {
        quota::charge(&data.visitor_days, charge, session)
            .await
            .map_err(attempt_error)
    }

    fn attempt_error(error: QuotaError) -> AttemptError {
        match error {
            QuotaError::Domain(error) => AttemptError::Domain(error),
            QuotaError::Driver(error) => AttemptError::Driver(error),
        }
    }
}

mod transactions {
    use std::future::Future;

    use cma_trigger::launch_store_transactions;
    use layer2_core::trigger_domain::LaunchStoreError;
    use mongodb::{bson::Timestamp, ClientSession};

    use super::MongoTriggerDefinitionStore;
    use crate::store::sandbox_mongo::wait_for_reconciliation;

    pub(super) use launch_store_transactions::{no_operation_time, still_unknown};

    pub(super) async fn snapshot_session(
        store: &MongoTriggerDefinitionStore,
        at: Timestamp,
    ) -> Result<ClientSession, LaunchStoreError> {
        launch_store_transactions::snapshot_session(&store.client, at).await
    }

    pub(super) async fn reconcile<T, F>(
        context: &'static str,
        commit_error: mongodb::error::Error,
        future: F,
    ) -> Result<T, LaunchStoreError>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, LaunchStoreError>> + Send + 'static,
    {
        launch_store_transactions::reconcile(commit_error, wait_for_reconciliation(context, future))
            .await
    }
}

pub(in crate::store) const LAUNCHES: &str = "trigger_launches";
pub(super) const LAUNCH_EVENTS: &str = "trigger_launch_events";
pub(super) const SERVICE_HANDOFFS: &str = "service_connection_handoffs";
pub(super) const INPUT_PROTOCOLS: &str = "trigger_launch_input_protocols";
pub(super) const TRANSACTION_ATTEMPTS: usize = 8;

#[derive(Clone)]
pub(in crate::store) struct LaunchCollections {
    visitor_days: Collection<Document>,
    settings: Collection<Document>,
    admissions: Collection<Document>,
    sandboxes: Collection<Document>,
    model_budget: Collection<Document>,
    launches: Collection<Document>,
    events: Collection<Document>,
    handoffs: Collection<Document>,
    input_protocols: Collection<Document>,
}

impl LaunchCollections {
    pub(super) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
        use crate::store::schema::ensure_collections;
        ensure_collections(
            database,
            &[
                LAUNCHES,
                LAUNCH_EVENTS,
                SERVICE_HANDOFFS,
                INPUT_PROTOCOLS,
                visitor_quota::COLLECTION,
            ],
        )
        .await?;
        let collections = Self::handles(database);
        create_indexes(
            &collections.launches,
            indexes::launch_indexes(),
            "Trigger Launch",
        )
        .await?;
        create_indexes(
            &collections.events,
            indexes::event_indexes(),
            "Trigger Launch event",
        )
        .await?;
        create_indexes(
            &collections.handoffs,
            indexes::handoff_indexes(),
            "service connection handoff",
        )
        .await?;
        visitor_quota::ensure_indexes(&collections).await?;
        Ok(())
    }

    pub(super) fn handles(database: &Database) -> Self {
        Self {
            visitor_days: majority_collection(database, visitor_quota::COLLECTION),
            settings: majority_collection(database, "platform_settings"),
            admissions: majority_collection(database, "sandbox_admissions"),
            sandboxes: majority_collection(database, "sandboxes"),
            model_budget: majority_collection(database, crate::store::budget::COLLECTION),
            launches: majority_collection(database, LAUNCHES),
            events: majority_collection(database, LAUNCH_EVENTS),
            handoffs: majority_collection(database, SERVICE_HANDOFFS),
            input_protocols: majority_collection(database, INPUT_PROTOCOLS),
        }
    }
}

// formal: no decision — Register the supplied indexes and preserve startup error context.
async fn create_indexes(
    collection: &Collection<Document>,
    indexes: Vec<IndexModel>,
    context: &str,
) -> Result<(), StoreError> {
    crate::store::schema::startup_indexes(collection, indexes)
        .await
        .map_err(|error| StoreError::Unavailable(format!("create {context} indexes: {error}")))
}

#[async_trait::async_trait]
impl LaunchStore for MongoTriggerDefinitionStore {
    async fn visitor_launches_admitted(
        &self,
        owner: &SubjectId,
        utc_day: u64,
    ) -> Result<u32, LaunchStoreError> {
        visitor_quota::admitted(&self.launch_data, owner, utc_day).await
    }

    async fn admit_launch(
        &self,
        admission: LaunchAdmission,
    ) -> Result<LaunchAdmissionResult, LaunchStoreError> {
        admission::admit(self, admission).await
    }

    async fn launch_by_command(
        &self,
        owner: &SubjectId,
        public_id: &PublicTriggerId,
        command_key_hash: &str,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        queries::by_command(self, owner, public_id, command_key_hash).await
    }

    async fn launch(
        &self,
        id: &LaunchId,
        owner: &SubjectId,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        queries::owned(self, id, owner).await
    }

    async fn list_launches(
        &self,
        owner: &SubjectId,
        page: &LaunchPageRequest,
    ) -> Result<LaunchPage, LaunchStoreError> {
        queries::list_owner(self, owner, page).await
    }

    async fn source_launch(
        &self,
        owner: &SubjectId,
        agent_id: &layer2_core::AgentId,
        trigger: Option<&layer2_core::ids::TriggerId>,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        queries::source_launch(self, owner, agent_id, trigger).await
    }

    async fn placement_stats(
        &self,
        trigger_id: &layer2_core::trigger_domain::TriggerId,
    ) -> Result<Vec<LaunchPlacementStats>, LaunchStoreError> {
        queries::placement_stats(self, trigger_id).await
    }

    async fn commit_launch(&self, commit: LaunchCommit) -> Result<Launch, LaunchStoreError> {
        commits::commit(self, commit).await
    }

    async fn launch_events(
        &self,
        id: &LaunchId,
        owner: &SubjectId,
        after: u64,
        limit: u16,
    ) -> Result<Vec<LaunchEvent>, LaunchStoreError> {
        cma_trigger::launch_store_event_log::validate_limit(limit)?;
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let launch = queries::snapshot_owned_launch(self, id, owner, &mut session).await?;
        cma_trigger::launch_event_snapshot::read(
            &self.launch_data.events,
            id,
            launch.map(|launch| launch.event_head),
            after,
            limit,
            &mut session,
        )
        .await
    }

    async fn due_launches(&self, now: &str, limit: u16) -> Result<Vec<LaunchId>, LaunchStoreError> {
        queries::due(self, now, limit).await
    }

    async fn claim_launch(
        &self,
        id: &LaunchId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Launch>, LaunchStoreError> {
        claims::claim(self, id, holder, now, lease_expires_at).await
    }
}

#[async_trait::async_trait]
impl ServiceConnectionStore for MongoTriggerDefinitionStore {
    async fn handoff_by_intent(
        &self,
        owner: &SubjectId,
        launch_id: &LaunchId,
        intent_id: &str,
    ) -> Result<Option<ServiceConnectionHandoff>, LaunchStoreError> {
        queries::handoff_by_intent(self, owner, launch_id, intent_id).await
    }

    async fn create_handoff(
        &self,
        handoff: ServiceConnectionHandoff,
    ) -> Result<ServiceConnectionHandoff, LaunchStoreError> {
        handoffs::create(self, handoff).await
    }

    async fn handoff(
        &self,
        id: &ServiceHandoffId,
        owner: &SubjectId,
    ) -> Result<Option<ServiceConnectionHandoff>, LaunchStoreError> {
        handoffs::owned(self, id, owner).await
    }

    async fn save_handoff(
        &self,
        expected_revision: u64,
        handoff: ServiceConnectionHandoff,
    ) -> Result<ServiceConnectionHandoff, LaunchStoreError> {
        handoffs::save(self, expected_revision, handoff).await
    }
}

pub(super) fn unavailable(error: impl std::fmt::Display) -> LaunchStoreError {
    LaunchStoreError::Unavailable(error.to_string())
}

pub(super) fn corrupt(detail: impl Into<String>) -> LaunchStoreError {
    LaunchStoreError::Corrupt(detail.into())
}

pub(super) fn trigger_error(
    error: layer2_core::trigger_domain::TriggerStoreError,
) -> LaunchStoreError {
    use layer2_core::trigger_domain::TriggerStoreError;

    match error {
        TriggerStoreError::Unavailable(detail) => LaunchStoreError::Unavailable(detail),
        TriggerStoreError::Corrupt(detail) => LaunchStoreError::Corrupt(detail),
        TriggerStoreError::Validation(error) => LaunchStoreError::Validation(error),
        TriggerStoreError::NotFound
        | TriggerStoreError::Duplicate
        | TriggerStoreError::Conflict { .. }
        | TriggerStoreError::AlreadyPublished
        | TriggerStoreError::Reference(_)
        | TriggerStoreError::ProfileReferenced { .. } => LaunchStoreError::TriggerUnavailable,
    }
}

pub(in crate::store) fn decode_launch_aggregate(
    document: &Document,
) -> Result<Launch, LaunchStoreError> {
    documents::read_launch(document).map(|stored| stored.launch)
}
