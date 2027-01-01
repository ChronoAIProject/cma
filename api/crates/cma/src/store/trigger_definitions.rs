//! Versioned public-link Trigger definitions in MongoDB.
//!
//! This adapter owns definition authoring, immutable revisions, placements,
//! and publication guards. Launch runtime authority is a separate contract.

use std::sync::{Arc, OnceLock};

use cma_trigger::trigger_definition_indexes as indexes;
use cma_core_store::credit_standing::{CreditPreflight, CreditStart};
use layer2_core::ids::{AgentProfileId, SandboxProfileId, SubjectId, WorkspaceProfileId};
use layer2_core::trigger_domain::{
    LaunchStoreError, Placement, PlacementId, PlacementUpdate, PublicTrigger, PublicTriggerId,
    Trigger, TriggerAvailability, TriggerContent, TriggerError, TriggerId, TriggerPage,
    TriggerPageRequest, TriggerPreview, TriggerRevision, TriggerStats, TriggerStore,
    TriggerStoreError,
};
use layer2_core::{SandboxId, StoreError};
use mongodb::bson::Document;
use mongodb::{Client, ClientSession, Collection, IndexModel};

use super::credit_admission_rules::{new_credit_verdict, NewCreditRefusal};
use super::outbox_debts::UnbindTarget;
use super::sandbox_mongo::MongoSandboxStore;

use super::durability::majority_collection;
use super::sandbox_mongo::MongoProfileStore;

pub(in crate::store) use launches::decode_launch_aggregate;
pub(in crate::store) use launches::input_protocol::require_document as require_input_protocol_document;
pub(super) use launches::LAUNCHES;

pub(in crate::store) use launches::due_filter;
mod admission;
pub(in crate::store) use admission::{fence_new_agent_publisher, surviving_launch_revision};
pub(in crate::store) mod documents;
mod draft_admission;
mod launches;
mod mutations;
mod profile_resolution;
mod publication;
mod publisher_erasure;
mod queries;

pub(super) const TRIGGER_DEFINITIONS: &str = "trigger_definitions";
pub(super) const TRIGGER_DEFINITION_REVISIONS: &str = "trigger_definition_revisions";
pub(super) const MUTATION_ATTEMPTS: usize = 8;

#[derive(Clone)]
pub struct MongoTriggerDefinitionStore {
    pub(super) initial_settings: super::settings_defaults::InitialSettings,
    pub(super) empty_discovery: super::empty_discovery::Policy,
    pub(super) client: Client,
    pub(super) definitions: Collection<Document>,
    pub(super) revisions: Collection<Document>,
    pub(super) profiles: Arc<MongoProfileStore>,
    pub(super) global_sandbox_limit: u16,
    pub(super) launch_admission_policy: layer2_core::trigger_domain::LaunchAdmissionPolicy,
    pub(super) launch_data: launches::LaunchCollections,
    credit_store: Arc<OnceLock<Arc<MongoSandboxStore>>>,
}

// formal: no decision — Register the supplied indexes and preserve startup error context.
async fn create_indexes(
    collection: &Collection<Document>,
    indexes: Vec<IndexModel>,
    context: &str,
) -> Result<(), StoreError> {
    crate::store::schema::startup_indexes(collection, indexes)
        .await
        .map_err(|error| StoreError::Unavailable(format!("{context} indexes: {error}")))
}

impl MongoTriggerDefinitionStore {
    pub(crate) fn install_credit_store(
        &self,
        store: Arc<MongoSandboxStore>,
    ) -> Result<(), &'static str> {
        self.credit_store
            .set(store)
            .map_err(|_| "Launch credit store was already installed")
    }

    // formal: blocked — Refresh standing for the supplied Launch payer. | Async Usage standing port | Pass the original payer with Ordinary and let the session gate handle any missing observation. | store::trigger_definitions::launch_mongo_integration_tests::credit_standing::launch_replay_skips_standing_and_restricted_visitor_cannot_start
    async fn launch_credit_preflight(&self, payer: &SubjectId) -> Option<CreditPreflight> {
        let store = self.credit_store.get()?;
        store
            .credit_preflight(payer, CreditStart::Ordinary)
            .await
            .ok()
            .flatten()
    }

    // formal: core — Use the shared admission verdict on the actual Launch session result or disabled port. | store::credit_admission_rules::new_credit_verdict
    async fn check_launch_credit(
        &self,
        session: &mut ClientSession,
        payer: &SubjectId,
        credit: Option<&CreditPreflight>,
    ) -> mongodb::error::Result<Result<(), LaunchStoreError>> {
        let observed = match self.credit_store.get() {
            Some(store) => Some(store.read_credit_admission(session, payer, credit).await),
            None => None,
        };
        Ok(
            new_credit_verdict(observed)?.map_err(|refusal| match refusal {
                NewCreditRefusal::Restricted => LaunchStoreError::CreditRestricted,
                NewCreditRefusal::Unavailable => LaunchStoreError::Unavailable(
                    layer2_core::sandbox::store::SandboxStoreError::Unavailable(
                        "owner credit standing is unavailable".into(),
                    )
                    .to_string(),
                ),
            }),
        )
    }

    pub(crate) fn with_initial_settings(
        mut self,
        initial: super::settings_defaults::InitialSettings,
    ) -> Self {
        self.initial_settings = initial;
        self
    }

    pub(crate) fn with_launch_admission_policy(
        mut self,
        policy: layer2_core::trigger_domain::LaunchAdmissionPolicy,
    ) -> Self {
        self.launch_admission_policy = policy;
        self
    }

    pub(crate) fn launch_admission_policy(
        &self,
    ) -> layer2_core::trigger_domain::LaunchAdmissionPolicy {
        self.launch_admission_policy
    }

    pub(crate) fn with_global_sandbox_limit(mut self, limit: u16) -> Self {
        self.global_sandbox_limit = limit;
        self
    }

    #[cfg(test)]
    pub(crate) async fn open(
        client: &Client,
        database_name: &str,
        profiles: Arc<MongoProfileStore>,
    ) -> Result<Self, StoreError> {
        let database = client.database(database_name);
        super::sandbox_mongo::require_transaction_topology(&database).await?;
        Self::prepare_schema(&database).await?;
        Ok(Self::handles(&database, profiles))
    }

    pub(super) async fn prepare_schema(database: &mongodb::Database) -> Result<(), StoreError> {
        crate::store::schema::ensure_collections(
            database,
            &[TRIGGER_DEFINITIONS, TRIGGER_DEFINITION_REVISIONS],
        )
        .await?;
        launches::LaunchCollections::prepare_schema(database).await?;
        let profiles = Arc::new(MongoProfileStore::handles(database));
        let store = Self::handles(database, profiles);
        create_indexes(
            &store.definitions,
            indexes::definition_indexes(),
            "Trigger definition",
        )
        .await?;
        create_indexes(
            &store.revisions,
            indexes::revision_indexes(),
            "Trigger definition revision",
        )
        .await
    }

    pub(super) fn handles(database: &mongodb::Database, profiles: Arc<MongoProfileStore>) -> Self {
        Self {
            initial_settings: Default::default(),
            empty_discovery: Default::default(),
            client: database.client().clone(),
            definitions: majority_collection(database, TRIGGER_DEFINITIONS),
            revisions: majority_collection(database, TRIGGER_DEFINITION_REVISIONS),
            profiles,
            launch_data: launches::LaunchCollections::handles(database),
            global_sandbox_limit: 0,
            launch_admission_policy: Default::default(),
            credit_store: Default::default(),
        }
    }
}

#[async_trait::async_trait]
impl TriggerStore for MongoTriggerDefinitionStore {
    async fn create_trigger(&self, trigger: Trigger) -> Result<(), TriggerStoreError> {
        trigger.validate()?;
        if trigger.availability != TriggerAvailability::Draft
            || trigger.public_id.is_some()
            || !trigger.revisions.is_empty()
        {
            return Err(TriggerError::new("invalid_trigger_state", "availability").into());
        }
        draft_admission::create(self, &trigger).await
    }

    async fn trigger(
        &self,
        id: &TriggerId,
        owner: &SubjectId,
    ) -> Result<Option<Trigger>, TriggerStoreError> {
        Ok(queries::owned(self, id, owner)
            .await?
            .map(|stored| stored.trigger))
    }

    async fn delete_trigger(
        &self,
        id: &TriggerId,
        owner: &SubjectId,
        archived_at: String,
    ) -> Result<(), TriggerStoreError> {
        mutations::delete(self, id, owner, archived_at).await
    }

    async fn trigger_revision(
        &self,
        id: &TriggerId,
        digest: &str,
    ) -> Result<Option<TriggerRevision>, TriggerStoreError> {
        queries::revision(self, id, digest).await
    }

    async fn trigger_publisher_erased(
        &self,
        id: &TriggerId,
        digest: &str,
        public_id: &PublicTriggerId,
    ) -> Result<bool, TriggerStoreError> {
        publisher_erasure::prove(self, id, digest, public_id).await
    }

    async fn save_draft(
        &self,
        id: &TriggerId,
        owner: &SubjectId,
        expected: u64,
        draft: TriggerContent,
        updated_at: String,
    ) -> Result<Trigger, TriggerStoreError> {
        draft_admission::save(self, id, owner, expected, draft, updated_at).await
    }

    async fn publish_trigger(
        &self,
        id: &TriggerId,
        owner: &SubjectId,
        expected: u64,
        published_at: String,
    ) -> Result<PublicTrigger, TriggerStoreError> {
        publication::publish(self, id, owner, expected, published_at).await
    }

    async fn trigger_by_public_id(
        &self,
        id: &PublicTriggerId,
    ) -> Result<Option<PublicTrigger>, TriggerStoreError> {
        queries::public(self, id).await
    }

    async fn preview_by_public_id(
        &self,
        id: &PublicTriggerId,
        publisher_display_name: String,
    ) -> Result<Option<TriggerPreview>, TriggerStoreError> {
        let Some(public) = queries::public(self, id).await? else {
            return Ok(None);
        };
        let profiles =
            profile_resolution::read_exact(self, &public.revision.content.target).await?;
        Ok(Some(TriggerPreview::project(
            public.availability,
            &public.revision,
            publisher_display_name,
            &profiles,
        )?))
    }

    async fn list_own_triggers(
        &self,
        owner: &SubjectId,
        page: &TriggerPageRequest,
    ) -> Result<TriggerPage<Trigger>, TriggerStoreError> {
        queries::list_owner(self, owner, page).await
    }

    async fn retire_trigger(
        &self,
        id: &TriggerId,
        owner: &SubjectId,
        retired_at: String,
    ) -> Result<Trigger, TriggerStoreError> {
        mutations::owned(self, id, owner, |trigger| {
            trigger.retire(retired_at.clone())?;
            Ok(trigger.clone())
        })
        .await
    }

    async fn create_placement(
        &self,
        trigger_id: &TriggerId,
        owner: &SubjectId,
        source_url: String,
        label: String,
    ) -> Result<Placement, TriggerStoreError> {
        let placement = Placement::new(source_url, label)?;
        mutations::owned(self, trigger_id, owner, |trigger| {
            trigger.add_placement(placement.clone())?;
            Ok(placement.clone())
        })
        .await
    }

    async fn placement(
        &self,
        trigger_id: &TriggerId,
        owner: &SubjectId,
        placement_id: &PlacementId,
    ) -> Result<Option<Placement>, TriggerStoreError> {
        Ok(queries::owned(self, trigger_id, owner)
            .await?
            .and_then(|stored| {
                stored
                    .trigger
                    .placements
                    .into_iter()
                    .find(|placement| &placement.id == placement_id)
            }))
    }

    async fn list_placements(
        &self,
        trigger_id: &TriggerId,
        owner: &SubjectId,
        include_retired: bool,
    ) -> Result<Vec<Placement>, TriggerStoreError> {
        let stored = queries::owned(self, trigger_id, owner)
            .await?
            .ok_or(TriggerStoreError::NotFound)?;
        Ok(stored
            .trigger
            .placements
            .into_iter()
            .filter(|placement| include_retired || placement.retired_at.is_none())
            .collect())
    }

    async fn update_placement(
        &self,
        trigger_id: &TriggerId,
        owner: &SubjectId,
        placement_id: &PlacementId,
        update: PlacementUpdate,
    ) -> Result<Placement, TriggerStoreError> {
        mutations::owned(self, trigger_id, owner, |trigger| {
            trigger
                .update_placement(placement_id, update.clone())
                .map_err(Into::into)
        })
        .await
    }

    async fn retire_placement(
        &self,
        trigger_id: &TriggerId,
        owner: &SubjectId,
        placement_id: &PlacementId,
        retired_at: String,
    ) -> Result<Placement, TriggerStoreError> {
        mutations::owned(self, trigger_id, owner, |trigger| {
            trigger
                .retire_placement(placement_id, retired_at.clone())
                .map_err(Into::into)
        })
        .await
    }

    async fn record_launch(&self, id: &TriggerId) -> Result<TriggerStats, TriggerStoreError> {
        mutations::record_launch(self, id).await
    }

    async fn record_agent_ready(&self, id: &TriggerId) -> Result<TriggerStats, TriggerStoreError> {
        mutations::record_ready(self, id).await
    }

    async fn guard_sandbox_profile_retirement(
        &self,
        id: &SandboxProfileId,
    ) -> Result<(), TriggerStoreError> {
        queries::guard(
            self,
            id.as_str(),
            "latest_sandbox_profile_id",
            "sandbox_profile_id",
            "record.revisions.content.target.sandbox_profile.id",
            |revision| &revision.content.target.sandbox_profile.id == id,
        )
        .await
    }

    async fn guard_workspace_profile_retirement(
        &self,
        id: &WorkspaceProfileId,
    ) -> Result<(), TriggerStoreError> {
        queries::guard(
            self,
            id.as_str(),
            "latest_workspace_profile_id",
            "workspace_profile_id",
            "record.revisions.content.target.workspace_profile.id",
            |revision| &revision.content.target.workspace_profile.id == id,
        )
        .await
    }

    async fn guard_agent_profile_retirement(
        &self,
        id: &AgentProfileId,
    ) -> Result<(), TriggerStoreError> {
        queries::guard(
            self,
            id.as_str(),
            "latest_agent_profile_id",
            "agent_profile_id",
            "record.revisions.content.target.agent_profile.id",
            |revision| &revision.content.target.agent_profile.id == id,
        )
        .await
    }
}

pub(super) fn driver_error(context: &str, error: mongodb::error::Error) -> TriggerStoreError {
    TriggerStoreError::Unavailable(format!("{context}: {error}"))
}

#[cfg(test)]
pub(in crate::store) mod integration_tests;
#[cfg(test)]
mod launch_mongo_integration_tests;
#[cfg(test)]
mod reference_integration_tests;

#[cfg(test)]
mod archive_mongo_tests;

/// Seal local routing and return only channels attached to the retired
/// bindings. Public Trigger profiles do not prove concrete route ownership.
pub(in crate::store) async fn disable_owned_triggers(
    store: &MongoSandboxStore,
    tx: &mut ClientSession,
    sandbox_id: &SandboxId,
    owner: &SubjectId,
    prefetched_bindings: Option<Vec<Document>>,
) -> Result<Vec<UnbindTarget>, mongodb::error::Error> {
    let bindings = store
        .retire_sandbox_route_bindings(tx, sandbox_id, owner, prefetched_bindings)
        .await?;
    if bindings.is_empty() {
        return Ok(Vec::new());
    }

    store
        .capture_owned_channel_routes(tx, &bindings, owner)
        .await
}
