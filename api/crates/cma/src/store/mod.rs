//! Durable adapters that do not depend on a resource aggregate.
mod admission_capacity;
mod admission_checks;

pub(crate) mod account_deletions;
pub(crate) mod account_erasure;
pub(crate) mod account_notices;
pub mod activity {
    use std::time::Duration;

    use layer2_core::StoreError;
    use mongodb::Client;

    use super::{
        migrations::activity_audit_index,
        schema::{Contract, StartupObserver},
    };

    pub(super) use cma_platform::activity_storage::application::insert_runtime_switch_activity;
    pub use cma_platform::activity_storage::mongo::MongoActivityStore;
    pub(super) use cma_platform::activity_storage::mongo::{ActivityDoc, ACTIVITY};
    pub(in crate::store) mod schema;

    #[cfg(test)]
    pub(crate) async fn open(
        client: &Client,
        database: &str,
        retention: Duration,
    ) -> Result<MongoActivityStore, StoreError> {
        open_with_schema(
            client,
            database,
            retention,
            &mut StartupObserver::new(Default::default()),
        )
        .await
    }

    pub(super) async fn open_with_schema(
        client: &Client,
        database: &str,
        retention: Duration,
        observer: &mut StartupObserver,
    ) -> Result<MongoActivityStore, StoreError> {
        let database = client.database(database);
        let assessment = observer
            .assess(Contract::Activity, schema::inspect(&database, retention))
            .await?;
        tracing::info!(
            audit_index_ready = assessment.capability.audit,
            global_page_index_ready = assessment.capability.global,
            "Activity query index observation"
        );
        Ok(MongoActivityStore::bind(
            &database,
            retention,
            assessment.capability.global,
            assessment
                .capability
                .audit
                .then(|| (activity_audit_index::INDEX, activity_audit_index::filter())),
        ))
    }
}

pub(crate) mod admission_ceilings;
pub(crate) mod admission_control;
#[cfg(test)]
mod admission_wake_test_support;
pub(crate) mod agent_access_requests;
mod agent_access_tools;
mod agent_admission;
mod agent_admission_records;
pub(crate) mod agent_capacity_recovery;
mod agent_capacity_recovery_presence;
mod agent_channel_usage;
mod agent_commands;
pub(crate) use agent_commands::reconcile_park::recovery as command_reconciliation_recovery;
pub(crate) use agent_commands::reconcile_park::Block as CommandReconciliationBlock;
pub(crate) use agent_commands::ApplyError as AgentCommandApplyError;
mod agent_connection_observations;
mod agent_control_attempt;
mod agent_control_lineage;
mod agent_control_receipt;
mod agent_control_store;
mod agent_control_transaction;
mod agent_conversation_store;
pub(crate) mod agent_failure_pacing;
pub(crate) mod agent_inspection_park;
mod agent_lifecycle_operations;
mod cancel_output_revisions;
pub(crate) use agent_lifecycle_operations::released::managed_lifecycle_release_lane;
mod agent_log;
mod agent_log_codec;
mod agent_log_integrity;
mod agent_log_reads;
pub(crate) mod agent_log_segment_reads;
pub(crate) mod agent_log_segments;
mod agent_log_store;
pub(crate) mod agent_log_telemetry;
mod agent_log_transcript;
mod agent_log_usage;
pub(crate) mod agent_observation;
mod agent_opening_reads;
pub(crate) mod agent_ownership;
mod agent_profiles;
mod agent_provenance;
mod agent_provenance_backfill;
mod agent_provenance_inventory;
mod agent_reads;
pub(crate) mod agent_receiver_pause;
pub(crate) mod agent_runtime_attachment;
mod agent_stop_runtime;
mod agent_task_status;
mod agent_title_claims;
mod agent_title_effect;
use cma_core_store::title_retry as agent_title_retry;
mod agent_title_state;
mod agent_title_writes;
mod agent_titles;
mod agent_tool_open;
mod agent_worker_capacity;
mod agent_worker_reconcile;
mod agent_worker_store;
pub(crate) mod agent_worker_transaction;
pub(crate) use agent_worker_transaction::startup_open;
pub(crate) mod stale_turns;
pub(crate) mod transaction_barrier;
pub(crate) mod turn_timeouts;
#[cfg(test)]
pub(crate) use agent_worker_transaction::adoption_probe;
#[cfg(test)]
pub(crate) use agent_worker_transaction::skill_result_test_support;
mod agent_worktree_recovery;
mod agent_worktree_recovery_records;
mod agent_write_coordination;
pub(crate) use agent_ownership::admission::PUBLISH_CONNECTION_DEADLINE;
mod agents;
pub mod auth;
mod billing_authority;
mod bindings;
pub(crate) mod bot_setup_contexts;
pub(crate) mod bot_setups;
pub(crate) mod bots;
#[cfg(test)]
mod bots_mongo_integration_tests;
mod budget;
mod member_write_diagnostics;
mod read_transaction;
pub(crate) use budget::inventory as turn_budget_inventory;
#[cfg(test)]
pub(crate) mod budget_test_fixture;
mod channel_storage_retention;
mod checkpoint_capture;
mod checkpoint_objects;
mod checkpoint_storage;
mod checkpoints;
mod child_writer_claims;
mod codex_subscriptions;
mod connection_recovery_activity;
mod contention;
mod cooperative_budget;
pub(crate) mod creation_outcomes;
use cma_platform::profiles::default_profiles;
pub mod directory;
mod durability;
mod empty_discovery;
mod encryption;
mod execution_sections;
mod initial_worktree_claim;
pub(crate) mod legal_consents;
mod media_uploads;
mod online_backfill;
pub(crate) mod provenance_progress;
pub(crate) mod registration_capacity;
mod retained_consents;
mod segment_response;
mod transaction_scope;
pub(crate) mod transaction_terminal;
pub(crate) use segment_response::emit as emit_response_reads;

pub(crate) async fn backfill_progress_command(
    arguments: &[String],
) -> Option<Result<serde_json::Value, &'static str>> {
    if online_backfill::is_command(arguments) {
        Some(online_backfill::command(arguments).await)
    } else if provenance_progress::is_command(arguments) {
        Some(provenance_progress::command(arguments).await)
    } else {
        None
    }
}

// Retain legacy persistence contracts for migration verification; production
// Gateway records belong to the independently deployed Event Gateway.
#[cfg(test)]
mod gateway_interactions;
#[cfg(test)]
mod gateway_records;
#[cfg(test)]
mod gateway_records_mongo_integration_tests;
pub(crate) mod guild_events;
pub(crate) mod guild_launch;
pub(crate) mod guild_registrations;
pub(crate) mod guild_runs;
pub(crate) mod guild_shares;
mod hierarchy;
#[allow(dead_code)] // Foundation primitives have no production capture worker.
pub(crate) mod home_backups;
mod launch_context;
#[cfg(test)]
mod launch_context_mongo_integration_tests;
pub(crate) mod launch_home_capacity;
pub(crate) mod ledger_census;
pub(crate) mod ledger_collection;
mod ledger_collection_progress;
pub(crate) mod ledger_retirement;
mod legacy_answer;
mod legacy_history;
mod legacy_schema;
mod lifecycle_execution;
pub(crate) mod lifecycle_transaction;
mod marketplace {
    use cma_platform::profiles::mongo_marketplace::{
        ForkInsert, MarketplaceWriteBackend, MongoMarketplace,
    };
    use layer2_core::ids::SubjectId;
    use layer2_core::profiles::store::{ProfileStoreError, ProfileUseRecorder};
    use layer2_core::profiles::{
        ForkedProfile, MarketplaceEntry, MarketplaceError, MarketplaceLocator, MarketplacePage,
        MarketplaceQuery, MarketplaceStore, ProfileCapacityBounds, ProfileVisibility,
    };

    use cma_platform::profiles::{
        draft_pins::Pins as PlatformPins,
        marketplace_mongo_write::{self, MarketplaceForkTransaction},
    };
    use mongodb::{bson::Document, Client, Database};

    use super::profile_draft_admission::{self, Error, Mutation, Pins};

    struct CmaMarketplaceFork;

    #[async_trait::async_trait]
    impl MarketplaceForkTransaction for CmaMarketplaceFork {
        async fn insert(
            &self,
            client: &Client,
            database: &Database,
            pins: PlatformPins,
            mutation: &Mutation,
        ) -> Result<Option<Document>, Error> {
            let mut pins = Pins::from_platform(pins);
            profile_draft_admission::transact(client, database, &mut pins, mutation).await
        }
    }

    use super::sandbox_mongo::MongoProfileStore;
    use super::{agent_profiles, sandbox_profiles, workspace_profiles};

    #[async_trait::async_trait]
    impl MarketplaceWriteBackend for MongoProfileStore {
        fn encode_fork(
            &self,
            fork: &ForkedProfile,
        ) -> Result<mongodb::bson::Document, ProfileStoreError> {
            match fork {
                ForkedProfile::Agent(profile) => agent_profiles::document(profile),
                ForkedProfile::Workspace(profile) => workspace_profiles::document(profile),
                ForkedProfile::Sandbox(profile) => sandbox_profiles::document(profile),
            }
        }

        async fn insert_fork(&self, write: ForkInsert<'_>) -> Result<(), MarketplaceError> {
            marketplace_mongo_write::insert_fork(&CmaMarketplaceFork, &self.client, write).await
        }
    }

    #[async_trait::async_trait]
    impl MarketplaceStore for MongoProfileStore {
        async fn list_marketplace(
            &self,
            query: &MarketplaceQuery,
        ) -> Result<MarketplacePage, MarketplaceError> {
            MongoMarketplace::new(self).list_marketplace(query).await
        }

        async fn read_marketplace(
            &self,
            locator: &MarketplaceLocator,
        ) -> Result<MarketplaceEntry, MarketplaceError> {
            MongoMarketplace::new(self).read_marketplace(locator).await
        }

        async fn set_profile_visibility(
            &self,
            owner: &SubjectId,
            locator: &MarketplaceLocator,
            visibility: ProfileVisibility,
            updated_at: String,
            bounds: ProfileCapacityBounds,
            scanner: &dyn layer2_core::profiles::PublicValueScanner,
        ) -> Result<(), MarketplaceError> {
            MongoMarketplace::new(self)
                .set_profile_visibility(owner, locator, visibility, updated_at, bounds, scanner)
                .await
        }

        async fn fork_profile(
            &self,
            owner: &SubjectId,
            locator: &MarketplaceLocator,
            revision: u32,
            now: String,
        ) -> Result<ForkedProfile, MarketplaceError> {
            MongoMarketplace::new(self)
                .fork_profile(owner, locator, revision, now)
                .await
        }
    }

    #[async_trait::async_trait]
    impl ProfileUseRecorder for MongoProfileStore {
        async fn record_profile_use(
            &self,
            locator: &MarketplaceLocator,
        ) -> Result<(), ProfileStoreError> {
            MongoMarketplace::new(self)
                .record_profile_use(locator)
                .await
        }
    }
}
#[cfg(test)]
mod marketplace_mongo_integration_tests;
mod marketplace_support {
    use std::{collections::BTreeMap, sync::RwLock};

    use cma_platform::profiles::{
        marketplace_mongo_read::marketplace_collections,
        mongo_marketplace::{MarketplaceCollections, MarketplaceReadBackend},
        AgentProfile, AgentProfileRevision, ProfileStoreError, SandboxProfile,
        SandboxProfileRevision, WorkspaceProfile, WorkspaceProfileRevision,
    };
    use layer2_core::StoreError;
    use mongodb::bson::Document;

    use super::{
        agent_profiles, directory,
        sandbox_mongo::{require_version, MongoProfileStore, DOCUMENT_SCHEMA_VERSION},
        sandbox_profiles, workspace_profiles,
    };

    #[async_trait::async_trait]
    impl MarketplaceReadBackend for MongoProfileStore {
        const SCHEMA_VERSION: i64 = DOCUMENT_SCHEMA_VERSION;

        fn collections(&self) -> MarketplaceCollections<'_> {
            marketplace_collections(self)
        }

        fn held_default_profiles(&self) -> &RwLock<Vec<String>> {
            &self.held_default_profiles
        }

        fn require_version(document: &Document) -> Result<(), String> {
            require_version(document)
        }

        fn read_agent(document: &Document) -> Result<AgentProfile, ProfileStoreError> {
            agent_profiles::read_profile(document)
        }

        fn read_workspace(document: &Document) -> Result<WorkspaceProfile, ProfileStoreError> {
            workspace_profiles::read_profile(document)
        }

        fn read_sandbox(document: &Document) -> Result<SandboxProfile, ProfileStoreError> {
            sandbox_profiles::read_profile(document)
        }

        fn read_agent_revision(
            document: &Document,
        ) -> Result<AgentProfileRevision, ProfileStoreError> {
            agent_profiles::read_revision(document)
        }

        fn read_workspace_revision(
            document: &Document,
        ) -> Result<WorkspaceProfileRevision, ProfileStoreError> {
            workspace_profiles::read_revision(document)
        }

        fn read_sandbox_revision(
            document: &Document,
        ) -> Result<SandboxProfileRevision, ProfileStoreError> {
            sandbox_profiles::read_revision(document)
        }

        async fn public_display_names(
            &self,
            database: &str,
            subjects: &[String],
        ) -> Result<BTreeMap<String, String>, StoreError> {
            directory::public_display_names(&self.client, database, subjects).await
        }
    }
}
pub(crate) mod measured_capture;
mod message_feedback;
pub(crate) mod migrations;
pub mod mongo;
pub(crate) mod runtime_switches;

fn mongo_request_unavailable(
    error: mongodb::error::Error,
) -> layer2_core::sandbox::store::SandboxStoreError {
    crate::startup::observe_mongo_request_error(&error);
    layer2_core::sandbox::store::SandboxStoreError::Unavailable(error.to_string())
}
mod mongo_diagnostics;
pub(crate) mod pending_launch_homes;
#[cfg(test)]
pub(crate) mod test_visibility;
#[cfg(test)]
pub(crate) use mongo_diagnostics::attach_readiness_fixture;
mod fresh_machine_origin;
mod managed_machine_origin;
pub(crate) mod mongo_latency;
pub(crate) mod mongo_read_telemetry;
pub(crate) mod native_prepared;
pub(crate) mod native_retirement_action;
pub mod operation;
mod operator_sandboxes;
pub(crate) mod outbox_debts;
mod platform_write_coordination;
use profile_storage_adapter::documents as profile_documents;
mod profile_draft_admission {
    use cma_kit_mongo::transactions::CommitResolution;
    use cma_platform::profiles::draft_admission::{self, DraftAdmissionPort};
    use mongodb::{bson::Document, Client, ClientSession, Database};

    use super::sandbox_mongo::{commit_transaction, start_transaction};
    use crate::store::transaction_terminal::GuardedTerminal as _;

    use cma_platform::profiles::draft_pins::Pins as PlatformPins;
    use layer2_core::{
        profiles::{SandboxProfile, WorkspaceProfile},
        trigger_domain::TriggerTarget,
        PlatformDefaults,
    };

    #[derive(Default)]
    pub(super) struct Pins {
        inner: PlatformPins,
        lifecycle: Option<(super::profile_mongo::ProfileLifecycleClaim, String)>,
    }

    impl Pins {
        pub(in crate::store) fn workspace(profile: &WorkspaceProfile) -> Self {
            Self {
                inner: PlatformPins::workspace(profile),
                lifecycle: None,
            }
        }

        pub(in crate::store) fn sandbox(profile: &SandboxProfile) -> Self {
            Self {
                inner: PlatformPins::sandbox(profile),
                lifecycle: None,
            }
        }

        pub(in crate::store) fn trigger(target: &TriggerTarget) -> Self {
            Self {
                inner: PlatformPins::profile_references(
                    &target.agent_profile,
                    &target.workspace_profile,
                    &target.sandbox_profile,
                ),
                lifecycle: None,
            }
        }

        pub(in crate::store) fn defaults(defaults: &PlatformDefaults) -> Self {
            Self {
                inner: PlatformPins::defaults(defaults),
                lifecycle: None,
            }
        }

        pub(in crate::store) fn from_platform(inner: PlatformPins) -> Self {
            Self {
                inner,
                lifecycle: None,
            }
        }

        pub(in crate::store) fn guard(&mut self, collection: &'static str, filter: Document) {
            self.inner.guard(collection, filter);
        }

        pub(in crate::store) fn guard_lifecycle(
            &mut self,
            claim: super::profile_mongo::ProfileLifecycleClaim,
            owner: String,
        ) {
            self.lifecycle = Some((claim, owner));
        }

        async fn check(
            &mut self,
            database: &Database,
            session: &mut ClientSession,
        ) -> mongodb::error::Result<bool> {
            let reader = super::profile_pin_admission::reader(database);
            if !self.inner.check(&reader, session).await? {
                return Ok(false);
            }
            if let Some((claim, owner)) = &self.lifecycle {
                claim.seal(database, Some(owner), session).await?;
            }
            Ok(true)
        }
    }
    mod profiles;
    pub(super) use cma_platform::profiles::draft_admission::{
        is_transaction_conflict, profile_error, Error, Mutation,
    };
    pub(super) use profiles::{create, save};

    struct CmaDraftAdmission<'a> {
        session: &'a mut ClientSession,
        db: &'a Database,
        pins: &'a mut Pins,
        mutation: &'a Mutation,
    }

    #[async_trait::async_trait]
    impl DraftAdmissionPort for CmaDraftAdmission<'_> {
        async fn start(&mut self) -> mongodb::error::Result<()> {
            start_transaction(self.session).await
        }

        async fn read_pins(&mut self) -> mongodb::error::Result<bool> {
            self.pins.check(self.db, self.session).await
        }

        async fn apply(&mut self) -> mongodb::error::Result<Option<Document>> {
            self.mutation.apply(self.db, self.session).await
        }

        async fn abort(&mut self) {
            let _ = self.session.abort_guarded().await;
        }

        async fn commit(&mut self) -> CommitResolution<mongodb::error::Error> {
            commit_transaction(self.session).await
        }

        async fn retire_failed_commit(&mut self) {
            // A read-only successor advances txnNumber without undoing any commit.
            if start_transaction(self.session).await.is_ok() {
                self.mutation
                    .establish_read_only_successor(self.session)
                    .await;
                let _ = self.session.abort_guarded().await;
            }
        }
    }

    pub(super) async fn transact(
        client: &Client,
        db: &Database,
        pins: &mut Pins,
        mutation: &Mutation,
    ) -> Result<Option<Document>, Error> {
        let mut session = client.start_session().await.map_err(Error::Driver)?;
        transact_in(&mut session, db, pins, mutation).await
    }

    pub(super) async fn transact_in(
        session: &mut ClientSession,
        db: &Database,
        pins: &mut Pins,
        mutation: &Mutation,
    ) -> Result<Option<Document>, Error> {
        draft_admission::transact_in(&mut CmaDraftAdmission {
            session,
            db,
            pins,
            mutation,
        })
        .await
    }
}
#[cfg(test)]
mod profile_initial_publication_mongo_tests;
mod profile_mongo {
    use cma_platform::profiles::mongo_store::{self, MongoProfileCollections, ProfileSchemaPort};
    use layer2_core::StoreError;
    use mongodb::{bson::Document, Collection, Database, IndexModel};

    #[cfg(test)]
    use mongodb::Client;

    /// Compatibility receiver for application-owned transaction and lifecycle adapters.
    #[derive(Clone)]
    pub struct MongoProfileStore {
        collections: MongoProfileCollections,
        pub(super) lifecycle_claim: Option<ProfileLifecycleClaim>,
        pub(super) startup_document_containment: bool,
    }

    impl std::ops::Deref for MongoProfileStore {
        type Target = MongoProfileCollections;

        fn deref(&self) -> &Self::Target {
            &self.collections
        }
    }

    struct CmaProfileSchema;

    #[async_trait::async_trait]
    impl ProfileSchemaPort for CmaProfileSchema {
        async fn ensure_collections(
            &mut self,
            database: &Database,
            names: &[&str],
        ) -> Result<(), StoreError> {
            super::schema::ensure_collections(database, names).await
        }

        async fn startup_indexes(
            &mut self,
            collection: &Collection<Document>,
            indexes: Vec<IndexModel>,
        ) -> mongodb::error::Result<()> {
            super::schema::startup_indexes(collection, indexes).await
        }
    }

    impl MongoProfileStore {
        #[cfg(test)]
        pub(crate) async fn open(client: &Client, name: &str) -> Result<Self, StoreError> {
            let database = client.database(name);
            Self::prepare_schema(&database).await?;
            Ok(Self::handles(&database))
        }

        pub(super) async fn prepare_schema(database: &Database) -> Result<(), StoreError> {
            mongo_store::prepare_schema(database, &mut CmaProfileSchema).await
        }

        pub(super) fn handles(database: &Database) -> Self {
            Self {
                collections: MongoProfileCollections::handles(database),
                lifecycle_claim: None,
                startup_document_containment: false,
            }
        }
    }

    #[derive(Clone)]
    pub(super) struct ProfileLifecycleClaim {
        owner: layer2_core::SubjectId,
        lease: super::LifecycleLease,
        writes: std::sync::Arc<tokio::sync::Mutex<()>>,
    }

    impl ProfileLifecycleClaim {
        pub(super) async fn seal(
            &self,
            database: &mongodb::Database,
            owner: Option<&str>,
            session: &mut mongodb::ClientSession,
        ) -> mongodb::error::Result<()> {
            if owner != Some(self.owner.as_str())
                || !super::agent_lifecycle_operations::seal_child_admission(
                    database,
                    self.owner.as_str(),
                    &self.lease.id,
                    &self.lease.token,
                    session,
                )
                .await?
            {
                return Err(mongodb::error::Error::custom(
                    "profile write lost its Agent lifecycle claim",
                ));
            }
            Ok(())
        }
    }

    impl MongoProfileStore {
        /// Bind the store used for this operation's immutable drafts and revisions.
        pub(crate) fn for_lifecycle(
            &self,
            owner: &layer2_core::SubjectId,
            lease: &super::LifecycleLease,
        ) -> Self {
            let mut scoped = self.clone();
            scoped.lifecycle_claim = Some(ProfileLifecycleClaim {
                owner: owner.clone(),
                lease: lease.clone(),
                writes: Default::default(),
            });
            scoped
        }

        pub(super) async fn serialize_lifecycle_profile_write(
            &self,
        ) -> Option<tokio::sync::MutexGuard<'_, ()>> {
            match &self.lifecycle_claim {
                // Agent and Workspace preparation can run in parallel, but their
                // transactions both write the same lifecycle claim row.
                Some(claim) => Some(claim.writes.lock().await),
                None => None,
            }
        }

        pub(super) async fn seal_profile_lifecycle(
            &self,
            owner: Option<&str>,
            session: &mut mongodb::ClientSession,
        ) -> Result<(), super::profiles::PublishError> {
            if let Some(claim) = &self.lifecycle_claim {
                let database = self.client.database(&self.agent_profiles.namespace().db);
                claim
                    .seal(&database, owner, session)
                    .await
                    .map_err(super::profiles::PublishError::Driver)?;
            }
            Ok(())
        }
    }
}
#[cfg(test)]
mod profile_operator_mongo_integration_tests;
mod profile_pin_admission {
    use cma_platform::profiles::pin_admission::{ProfilePinAdmission, ProfilePinDecoders};
    use layer2_core::bots::BotProfiles;
    use mongodb::{bson::Document, ClientSession, Database};

    use super::{
        agent_profiles, durability::majority_collection, sandbox_profiles, workspace_profiles,
    };

    pub(super) mod frozen;

    pub(super) fn reader(db: &Database) -> ProfilePinAdmission<'_> {
        ProfilePinAdmission {
            database: db,
            document_schema_version: super::schema::DOCUMENT_SCHEMA_VERSION,
            decoders: ProfilePinDecoders {
                agent: agent_profiles::read_revision,
                workspace: workspace_profiles::read_revision,
                sandbox: sandbox_profiles::read_revision,
            },
        }
    }

    pub(super) async fn bot_profiles(
        db: &Database,
        profiles: &BotProfiles,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        reader(db)
            .bot_profiles(
                (
                    profiles.sandbox.profile_id.as_str(),
                    profiles.sandbox.revision,
                    &profiles.sandbox.digest,
                ),
                (
                    profiles.workspace.profile_id.as_str(),
                    profiles.workspace.revision,
                    &profiles.workspace.digest,
                ),
                (
                    profiles.agent.profile_id.as_str(),
                    profiles.agent.revision,
                    &profiles.agent.digest,
                ),
                session,
            )
            .await
    }

    async fn exact(
        db: &Database,
        collection: &str,
        id: &str,
        revision: u32,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<Option<Document>> {
        reader(db).exact(collection, id, revision, session).await
    }

    pub(super) async fn sandbox(
        db: &Database,
        id: &str,
        revision: u32,
        digest: Option<&str>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        reader(db).sandbox(id, revision, digest, session).await
    }

    pub(super) async fn workspace(
        db: &Database,
        id: &str,
        revision: u32,
        digest: Option<&str>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        reader(db).workspace(id, revision, digest, session).await
    }

    pub(super) async fn agent(
        db: &Database,
        id: &str,
        revision: u32,
        digest: Option<&str>,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        reader(db).agent(id, revision, digest, session).await
    }
}
use profile_storage_adapter::references as profile_references;
mod profile_retained_reader;
mod profile_storage_adapter;
use profile_storage_adapter::queries as profiles;
pub(crate) mod request_limits;
mod resource_access;
mod retained_reopen;
pub(crate) mod retirement_archive;
mod sandbox_admission;
pub(crate) use sandbox_admission::atomic_create::HomeDispatch;
#[cfg(test)]
pub(crate) mod sandbox_admission_mongo_integration_tests;
pub(crate) mod sandbox_billing;
pub(crate) mod sandbox_colors;
mod sandbox_controls;
mod sandbox_credentials;
mod sandbox_events;
pub(crate) mod sandbox_maintenance;
mod sandbox_mongo;
#[cfg(test)]
mod sandbox_mongo_integration_tests;
mod snapshot_collection;
#[cfg(test)]
pub(crate) mod test_measurement;
#[cfg(test)]
mod worker_runtime_supervision_tests;
#[cfg(test)]
pub(crate) use sandbox_mongo_integration_tests::agent_worker_tests::reconciliation_context_tests::{
    retained_connection_agent, ReconnectAdapter,
};
#[cfg(test)]
pub(crate) use sandbox_mongo_integration_tests::capacity_fixtures::fill_normal_capacity as fill_agent_capacity_fixture;
#[cfg(test)]
pub(crate) const AGENT_STOP_CAPACITY_BYTES: usize = agent_log_integrity::STOP_AGENT_LOG_BYTES;
#[cfg(test)]
pub(crate) use sandbox_mongo_integration_tests::capacity_fixtures::fill_to as fill_agent_capacity_to_fixture;
#[cfg(test)]
pub(crate) use sandbox_mongo_integration_tests::capacity_fixtures::fingerprint as agent_capacity_fixture_fingerprint;
#[cfg(test)]
mod sandbox_operator_mongo_integration_tests;
mod sandbox_profiles;
mod sandbox_quarantine;
mod sandbox_reconciliation;
mod sandbox_sessions;
mod sandbox_transactions;
pub(crate) use sandbox_transactions::atomic_update::{
    ImageUpdateBatchDispatch, ImageUpdateEffect, ImageUpdatePermit, ImageUpdatePublication,
    ImageUpdateReopenChanges, ImageUpdateTargetFinality,
};
pub(crate) use sandbox_transactions::cold_allocation_custody::V2ExecutingHomeRecovery;
pub(crate) use sandbox_transactions::receiver_incarnation;
pub(crate) use sandbox_transactions::{LostIssuance, OwnedLeaseRenewal};
mod sandbox_unpublished_recovery;
pub(crate) mod sandbox_usage;
pub(crate) mod sandbox_usage_export;
mod sandbox_worker_store;
mod sandboxes;
#[cfg(test)]
mod sandboxes_tests;
pub(crate) mod schema;
#[cfg(test)]
mod stored_format_pins_tests;
#[cfg(test)]
pub(crate) async fn prepare_startup_floor_for_test(database: &mongodb::Database) {
    schema::floor_indexes::prepare_test_database(database).await;
}
/// Creates what the explicit Guild share schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_shares_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_shares::inspect(database).await.unwrap() {
        assert!(migrations::guild_shares::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit Guild launch schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_launch_for_test(database: &mongodb::Database) {
    for (collection, index) in migrations::guild_launch::inspect(database).await.unwrap() {
        assert!(
            migrations::guild_launch::create(database, collection, index)
                .await
                .unwrap()
        );
    }
}
/// Creates what the explicit Guild event schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_events_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_events::inspect(database).await.unwrap() {
        assert!(migrations::guild_events::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit Guild registration schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_registrations_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_registrations::inspect(database)
        .await
        .unwrap()
    {
        assert!(migrations::guild_registrations::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit Guild run schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_runs_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_runs::inspect(database).await.unwrap() {
        assert!(migrations::guild_runs::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit account notice schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_account_notices_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::account_notices::inspect(database)
        .await
        .unwrap()
    {
        assert!(migrations::account_notices::create(database, index)
            .await
            .unwrap());
    }
}
/// Creates what the explicit Guild launch mark schema step creates.
#[cfg(test)]
pub(crate) async fn prepare_guild_launch_marks_for_test(database: &mongodb::Database) {
    for (_, index) in migrations::guild_launch_marks::inspect(database)
        .await
        .unwrap()
    {
        assert!(migrations::guild_launch_marks::create(database, index)
            .await
            .unwrap());
    }
}
#[cfg(test)]
mod schema_mongo_integration_tests;
pub(crate) mod segment_operations;
pub mod settings {
    use cma_platform::settings_storage::mongo::{MongoSettingsStore, SettingsTransaction};
    use cma_platform::settings_storage::SETTINGS_ID;
    #[cfg(test)]
    use cma_platform::settings_storage::{SettingChanges, SettingsDoc};
    use layer2_core::platform::ConcurrencySettings;
    use layer2_core::{
        PlatformDefaults, PlatformSettingChanges, PlatformSettings, PlatformSettingsStore,
        StoreError, StoredPlatformSettings,
    };
    #[cfg(test)]
    use mongodb::bson::doc;
    use mongodb::{bson::Document, Client, Database};
    use tokio::sync::watch;

    use super::{
        profile_draft_admission::{self, Error as AdmissionError, Mutation, Pins},
        schema::{self, DOCUMENT_SCHEMA_VERSION},
    };

    pub(super) use cma_platform::settings_storage::mongo::SETTINGS;

    struct CmaSettingsTransaction;

    #[async_trait::async_trait]
    impl SettingsTransaction for CmaSettingsTransaction {
        const SCHEMA_VERSION: i64 = DOCUMENT_SCHEMA_VERSION;

        fn require_current(version: i64) -> Result<(), StoreError> {
            schema::require_current(version)
        }

        async fn transact(
            client: &Client,
            database: &Database,
            defaults: &PlatformDefaults,
            mutation: &Mutation,
        ) -> Result<Option<Document>, AdmissionError> {
            let mut pins = Pins::defaults(defaults);
            profile_draft_admission::transact(client, database, &mut pins, mutation).await
        }
    }

    pub(super) fn read_settings(document: Document) -> Result<StoredPlatformSettings, StoreError> {
        cma_platform::settings_storage::read_settings(document, schema::require_current)
    }

    #[cfg(test)]
    fn from_doc(document: SettingsDoc) -> Result<StoredPlatformSettings, StoreError> {
        cma_platform::settings_storage::from_doc(document, schema::require_current)
    }

    #[cfg(test)]
    fn update_pipeline(
        settings: &PlatformSettings,
        changes: Option<(u64, &PlatformSettingChanges)>,
    ) -> Result<Vec<Document>, StoreError> {
        cma_platform::settings_storage::update_pipeline(DOCUMENT_SCHEMA_VERSION, settings, changes)
    }

    /// Bind Platform settings persistence to the active application schema.
    pub struct MongoPlatformSettingsStore(MongoSettingsStore<CmaSettingsTransaction>);

    impl MongoPlatformSettingsStore {
        pub(crate) async fn read_for_startup(
            &self,
        ) -> Result<Option<StoredPlatformSettings>, StoreError> {
            match self.read().await {
                Ok(settings) => Ok(Some(settings)),
                Err(StoreError::Malformed(_)) => {
                    tracing::error!(
                        collection = SETTINGS,
                        record = SETTINGS_ID,
                        "Platform settings quarantined"
                    );
                    Ok(None)
                }
                Err(error) => Err(error),
            }
        }

        #[cfg(test)]
        pub(crate) async fn open(client: &Client, database: &str) -> Result<Self, StoreError> {
            Self::open_with_defaults(client, database, Default::default()).await
        }

        #[cfg(test)]
        pub(super) async fn open_with_defaults(
            client: &Client,
            database: &str,
            initial_settings: super::settings_defaults::InitialSettings,
        ) -> Result<Self, StoreError> {
            let database = client.database(database);
            Self::prepare_schema(&database).await?;
            schema::verify_existing_collections(&database, &[SETTINGS]).await?;
            Ok(Self::handles(&database, initial_settings))
        }

        pub(super) async fn prepare_schema(database: &mongodb::Database) -> Result<(), StoreError> {
            schema::ensure_collections(database, &[SETTINGS]).await
        }

        pub(super) fn handles(
            database: &mongodb::Database,
            initial_settings: super::settings_defaults::InitialSettings,
        ) -> Self {
            Self(MongoSettingsStore::handles(database, initial_settings))
        }

        pub(crate) fn concurrency(&self) -> watch::Receiver<(u64, ConcurrencySettings)> {
            self.0.concurrency()
        }

        pub(crate) fn refresh_concurrency(
            self: std::sync::Arc<Self>,
            stop: watch::Receiver<bool>,
        ) -> tokio::task::JoinHandle<()> {
            tokio::spawn(async move {
                let stopped = crate::shutdown::signalled(stop);
                tokio::pin!(stopped);
                let mut ticks = crate::worker_supervision::idle_discovery_ticker();
                loop {
                    tokio::select! {
                        biased;
                        () = &mut stopped => break,
                        _ = ticks.tick() => {}
                    }
                    // Local writes publish immediately. Poll once per serving AM for peer writes.
                    match tokio::time::timeout(std::time::Duration::from_secs(1), self.read()).await
                    {
                        Ok(Ok(_)) => {}
                        _ => {
                            metrics::counter!("cma_concurrency_refresh_failures_total").increment(1)
                        }
                    }
                }
            })
        }
    }

    #[async_trait::async_trait]
    impl PlatformSettingsStore for MongoPlatformSettingsStore {
        async fn read(&self) -> Result<StoredPlatformSettings, StoreError> {
            self.0.read().await
        }

        async fn replace_audited(
            &self,
            expected_revision: u64,
            settings: &PlatformSettings,
            changes: &PlatformSettingChanges,
            audit: &layer2_core::ActivityRecord,
        ) -> Result<StoredPlatformSettings, StoreError> {
            self.0
                .replace_settings(expected_revision, settings, Some(changes), Some(audit))
                .await
        }
    }

    impl MongoPlatformSettingsStore {
        #[cfg(test)]
        pub(crate) async fn replace(
            &self,
            expected_revision: u64,
            settings: &PlatformSettings,
        ) -> Result<StoredPlatformSettings, StoreError> {
            self.0
                .replace_settings(expected_revision, settings, None, None)
                .await
        }

        #[cfg(test)]
        pub(crate) async fn replace_with_changes(
            &self,
            expected_revision: u64,
            settings: &PlatformSettings,
            changes: &PlatformSettingChanges,
        ) -> Result<StoredPlatformSettings, StoreError> {
            self.0
                .replace_settings(expected_revision, settings, Some(changes), None)
                .await
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        mod transactions {
            include!("settings_transaction_tests.rs");
        }

        #[tokio::test]
        #[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
        async fn settings_quarantine_preserves_the_record_and_refuses_policy_reads() {
            use crate::auth::registration::RegistrationCapacity;

            let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
            let client = Client::with_uri_str(uri).await.unwrap();
            let name = format!("settings_quarantine_{}", uuid::Uuid::new_v4().simple());
            let database = client.database(&name);
            let store = MongoPlatformSettingsStore::open(&client, &name)
                .await
                .unwrap();
            let rows = database.collection::<Document>(SETTINGS);
            let broken = doc! {
                "_id": SETTINGS_ID, "revision": 1_i64,
                "document_schema_version": DOCUMENT_SCHEMA_VERSION, "settings": "invalid",
            };
            rows.insert_one(&broken).await.unwrap();
            let registrations =
                crate::store::MongoRegistrationCapacityStore::open(&client, &name, true)
                    .await
                    .unwrap();
            assert!(!registrations.available().await.unwrap());
            assert!(!registrations
                .admit(&layer2_core::SubjectId::new("new-subject"))
                .await
                .unwrap());
            for _ in 0..2 {
                assert_eq!(store.read_for_startup().await.unwrap(), None);
                assert!(matches!(store.read().await, Err(StoreError::Malformed(_))));
                assert_eq!(
                    rows.find_one(doc! {"_id": SETTINGS_ID}).await.unwrap(),
                    Some(broken.clone())
                );
            }
            database.drop().await.unwrap();
        }

        #[test]
        fn previous_writer_advancing_revision_masks_last_change() {
            let settings = PlatformSettings::default();
            let entries = PlatformSettingChanges::from([(
                "agent_log_retention".into(),
                layer2_core::PlatformSettingChange {
                    actor: layer2_core::SubjectId::new("operator-test"),
                    at: "2026-01-02T03:04:05Z".into(),
                    revision: 1,
                },
            )]);
            let metadata = mongodb::bson::serialize_to_bson(&SettingChanges {
                coverage_revision: 1,
                entries: entries.clone(),
            })
            .unwrap();
            let current = SettingsDoc {
                id: SETTINGS_ID.into(),
                document_schema_version: DOCUMENT_SCHEMA_VERSION,
                settings,
                revision: 1,
                concurrency: Default::default(),
                agent_open_concurrency: None,
                setting_changes: Some(metadata),
            };
            assert_eq!(from_doc(current.clone()).unwrap().changes, entries);
            let previous_writer = SettingsDoc {
                revision: 2,
                ..current
            };
            assert!(from_doc(previous_writer).unwrap().changes.is_empty());
        }

        #[test]
        fn stored_settings_validate_revision_and_quote_the_value() {
            assert!(from_doc(SettingsDoc {
                id: SETTINGS_ID.into(),
                document_schema_version: DOCUMENT_SCHEMA_VERSION,
                settings: PlatformSettings::default(),
                concurrency: Default::default(),
                agent_open_concurrency: None,
                revision: -1,
                setting_changes: None,
            })
            .is_err());
            let pipeline = update_pipeline(&PlatformSettings::default(), None).unwrap();
            let set = pipeline[0].get_document("$set").unwrap();
            assert_eq!(
                set.get_i64("document_schema_version").unwrap(),
                DOCUMENT_SCHEMA_VERSION
            );
            assert!(set
                .get_document("settings")
                .unwrap()
                .contains_key("$literal"));
        }

        #[test]
        fn disabled_settings_pipeline_keeps_the_predecessor_inactivity_shape() {
            let mut settings = PlatformSettings::default();
            settings.inactivity.pause_after_seconds = 1_200;
            let pipeline = update_pipeline(&settings, None).unwrap();
            let literal = pipeline[0]
                .get_document("$set")
                .unwrap()
                .get_document("settings")
                .unwrap()
                .get_document("$literal")
                .unwrap();
            assert_eq!(
                literal.get_document("inactivity").unwrap(),
                &doc! { "pause_after_seconds": 1_200_i64 }
            );
            assert_eq!(
                mongodb::bson::deserialize_from_document::<PlatformSettings>(literal.clone())
                    .unwrap(),
                settings
            );
        }
    }

    #[cfg(test)]
    mod concurrency_tests;
}
mod settings_barrier {
    use cma_platform::settings_storage::admission::{self, SettingsAdmission};
    use mongodb::{bson::Document, ClientSession, Collection};

    use super::{schema, settings_defaults::InitialSettings};

    pub(super) use admission::{Error, ProtectedSettings};

    const ADMISSION: SettingsAdmission =
        SettingsAdmission::new(schema::DOCUMENT_SCHEMA_VERSION, schema::require_current);

    pub(super) async fn read_or_bootstrap(
        collection: &Collection<Document>,
        initial: InitialSettings,
        session: &mut ClientSession,
    ) -> Result<ProtectedSettings, Error> {
        ADMISSION
            .read_or_bootstrap(collection, initial, session)
            .await
    }

    pub(super) async fn acquire(
        collection: &Collection<Document>,
        initial: InitialSettings,
        session: &mut ClientSession,
    ) -> Result<ProtectedSettings, Error> {
        ADMISSION.acquire(collection, initial, session).await
    }

    pub(super) async fn increment(
        collection: &Collection<Document>,
        counter: &str,
        session: &mut ClientSession,
    ) -> Result<(), Error> {
        ADMISSION.increment(collection, counter, session).await
    }

    #[cfg(test)]
    pub(super) mod test_support;

    #[cfg(test)]
    mod mongo_tests;
}
pub(crate) use cma_platform::settings_defaults;
mod shared_child_capacity;
pub(crate) mod suggestion_control;
mod suggestions;
pub(crate) mod task_audit;
mod trigger_definitions;
mod trigger_first_messages;
mod work_claim_authority;
mod work_lease_parent;
mod work_lease_renewal;
mod work_lease_update;
mod work_publication;
mod work_schema;
pub(crate) use work_schema::ActiveReceiverPurpose;
pub(crate) mod worker_observations;
mod workspace_admission;
mod workspace_prepare_recovery;
mod workspace_profiles;
mod workspace_removal;
mod workspace_worker_store;
#[cfg(test)]
pub(crate) use workspace_worker_store::{WorkspacePublicationGate, WORKSPACE_PUBLICATION_GATE};
mod workspaces;
mod worktrees;

pub use activity::MongoActivityStore;
pub use admission_ceilings::MongoAdmissionCeilingsStore;
pub use admission_control::MongoAdmissionControlStore;
#[cfg(test)]
pub(crate) use agent_access_tools::fixtures as agent_access_fixtures;
pub(crate) use agent_access_tools::MongoAgentAccessToolSource;
pub(crate) use agent_lifecycle_operations::canary_admission as runtime_canary;
pub(crate) use agent_lifecycle_operations::canary_key;
pub(crate) use agent_lifecycle_operations::{
    CanaryProfiles, CreateResult, LifecycleAdmission, LifecycleBehavior, LifecycleCreateError,
    LifecycleInput, LifecycleLease, LifecycleRecord, LifecycleTakeover, MongoAgentLifecycleStore,
    PublicRepositoryPin, RepositoryAccessPin, DISCOVERY_BATCH, HEARTBEAT,
};
pub use auth::MongoAuthStore;
pub(crate) use bindings::{MongoBindingCredentials, MongoProviderToolSource};
pub use checkpoint_objects::MongoCheckpointObjectStore;
pub(crate) use checkpoint_storage::CheckpointBlobStore;
#[cfg(test)]
pub(crate) use checkpoint_storage::RetiredCheckpointStorage;
pub(crate) use codex_subscriptions::MongoSubscriptionStore;
pub(crate) use contention::backoff as contention_backoff;
pub(crate) use default_profiles::DefaultProfileSpec;
pub use directory::MongoUserDirectoryStore;
pub(crate) use encryption::AuthEncryptionKey;
pub(crate) use member_write_diagnostics::driver_code;
pub use mongo::MongoStores;
pub use operation::MongoOperationStore;
pub use registration_capacity::MongoRegistrationCapacityStore;
pub(crate) use sandbox_credentials::{
    custody::finalize_retired_credential_custody, MongoSandboxCredentialStore,
};
pub(crate) use sandbox_mongo::{
    commit_transaction, is_confirmed_body_retry, is_transient, start_transaction, CommitOutcome,
    TRANSACTION_ATTEMPTS,
};
pub use sandbox_mongo::{MongoProfileStore, MongoSandboxStore};
pub use settings::MongoPlatformSettingsStore;
pub use trigger_definitions::MongoTriggerDefinitionStore;

pub(crate) mod event_workers;
pub(crate) mod isolation;
mod legacy_finalization;
mod legacy_reuse_lifecycle;
mod legacy_sandbox;
pub(crate) mod runtime_routing;

pub(crate) mod released_runtimes;
pub(crate) mod warm_pools_v2;

// Measured reporting read models (#1332); independent of lifecycle writes.
pub(crate) mod allocation_buckets;
pub(crate) mod sandbox_metric_bindings;
pub(crate) mod sandbox_metric_rollups;
pub(crate) mod sandbox_usage_rollups;
pub(crate) mod usage_reports;

#[cfg(test)]
pub(crate) async fn open_pointer_fixture_sandbox_store(
    database: &mongodb::Database,
    pin: String,
    released: std::sync::Arc<released_runtimes::StoreReleasedRuntime>,
) -> Result<MongoSandboxStore, layer2_core::StoreError> {
    let mut store = MongoSandboxStore::open(database.client(), database.name())
        .await?
        .with_managed_runtime_version(pin);
    store.released_lanes = Some(released.lanes.clone());
    Ok(store.with_released_runtime(released))
}

impl MongoSandboxStore {
    pub(crate) fn scoped_agent_startup_writes(
        self: &std::sync::Arc<Self>,
    ) -> Option<crate::sandbox::AgentStartupWrites> {
        let ownership = self.agent_ownership.clone()?;
        let custody = std::sync::Arc::new(
            agent_log_segments::startup_failure::MongoAgentStartupCustody::new(self.clone()),
        );
        Some(crate::sandbox::AgentStartupWrites::new(
            self.client.clone(),
            self.agents.clone(),
            custody,
            ownership,
        ))
    }
}
