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
mod marketplace;
#[cfg(test)]
mod marketplace_mongo_integration_tests;
mod marketplace_support;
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

    pub(super) use cma_platform::profiles::draft_pins::Pin;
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

        pub(in crate::store) fn strict(pin: Pin) -> Self {
            Self {
                inner: PlatformPins::strict(pin),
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
pub mod settings;
mod settings_barrier;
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
