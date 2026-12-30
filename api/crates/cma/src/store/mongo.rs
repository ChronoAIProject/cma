//! One MongoDB connection shared by the retained durable adapters.
use std::{sync::Arc, time::Duration};

use layer2_core::StoreError;
use mongodb::Client;

use super::{
    AuthEncryptionKey, MongoActivityStore, MongoAdmissionControlStore, MongoAuthStore,
    MongoOperationStore, MongoPlatformSettingsStore, MongoProfileStore,
    MongoSandboxCredentialStore, MongoSandboxStore, MongoTriggerDefinitionStore,
    MongoUserDirectoryStore,
};

mod creation_outcomes;
mod options;
mod readiness;
mod schema_inventory;
use options::connection_options;
#[cfg(test)]
pub(super) use options::STARTUP_COMMANDS;
pub(crate) use readiness::MongoReadiness;

#[path = "account_mongo.rs"]
mod account;
pub(crate) use account::MongoAccountStores;

pub(crate) struct MongoConnectionPolicy {
    pub authority: cma_service_auth::mongodb_authority::MongoAuthorityMode,
    pub agent_manager_replicas: bool,
    pub startup_schema: crate::config::StartupSchemaMode,
    pub shared_observation: bool,
    pub initial_settings: super::settings_defaults::InitialSettings,
    /// The process's single released-default authority; fixtures may omit it.
    pub released: Option<Arc<dyn layer3_adapter::ReleasedRuntimeSource>>,
    pub runtime_pointer_required: bool,
    pub startup_document_containment: bool,
}

/// Aggregate-neutral stores opened atomically at process startup.
pub struct MongoStores {
    /// The one released-default authority for new work in this process.
    pub(crate) released_runtime: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
    pub(crate) runtime_pointer: Option<Arc<super::released_runtimes::StoreReleasedRuntime>>,
    pub(crate) account_deletions: Arc<super::account_deletions::MongoAccountDeletionStore>,
    pub(crate) request_limits: Arc<super::request_limits::MongoRequestLimits>,
    pub(crate) document_artifacts:
        Arc<crate::composition::document_persistence::MongoDocumentStore>,
    pub(crate) message_feedback: Arc<super::message_feedback::MongoMessageFeedbackStore>,
    /// Owner presentation palettes, kept apart from the strictly read Sandbox records.
    pub(crate) sandbox_colors: Arc<super::sandbox_colors::MongoSandboxColorStore>,
    pub(crate) event_workers: Arc<super::event_workers::MongoEventWorkerProfileStore>,
    pub(crate) bot_setups: Arc<super::bot_setups::MongoBotSetupStore>,
    pub(crate) bot_setup_contexts: Arc<super::bot_setup_contexts::MongoBotSetupContextStore>,
    pub(crate) bots: Arc<super::bots::MongoBotStore>,
    /// Sandbox -> Workspace -> Worktree -> Agent aggregates and logs.
    pub sandbox_model: Arc<MongoSandboxStore>,
    /// Profile drafts, immutable revisions, and ownership indexes.
    pub sandbox_profiles: Arc<MongoProfileStore>,
    /// Encrypted one-time key values awaiting runtime acknowledgement.
    pub(crate) sandbox_credentials: Arc<MongoSandboxCredentialStore>,
    /// Versioned Trigger definitions, placements, and immutable revisions.
    #[allow(dead_code)] // Opened and validated here; #824 composes the public routes.
    pub trigger_definitions: Arc<MongoTriggerDefinitionStore>,
    pub auth: Arc<MongoAuthStore>,
    pub(crate) codex_subscriptions: Arc<super::MongoSubscriptionStore>,
    pub activity: Arc<MongoActivityStore>,
    pub users: Arc<MongoUserDirectoryStore>,
    /// Legal-document acceptances on the same retained directory rows.
    pub(crate) legal_consents: Arc<super::legal_consents::MongoLegalConsentStore>,
    pub settings: Arc<MongoPlatformSettingsStore>,
    pub admission_control: Arc<MongoAdmissionControlStore>,
    pub admission_ceilings: Arc<super::MongoAdmissionCeilingsStore>,
    pub(crate) registration_capacity: Arc<super::MongoRegistrationCapacityStore>,
    pub operations: Arc<MongoOperationStore>,
    pub(crate) agent_lifecycle: Arc<super::MongoAgentLifecycleStore>,
    client: Client,
    database: String,
    initial_settings: super::settings_defaults::InitialSettings,
}

impl MongoStores {
    pub(crate) fn runtime_switch_database(&self) -> mongodb::Database {
        self.client.database(&self.database)
    }

    pub(crate) async fn configure_admission_ceilings(
        mut self,
        deployment_limit: u16,
        writes_enabled: bool,
        pending_home_reconciliation: bool,
    ) -> Result<Self, StoreError> {
        if writes_enabled {
            self.registration_capacity = Arc::new(
                super::MongoRegistrationCapacityStore::open_existing(
                    &self.client.database(&self.database),
                    true,
                    self.initial_settings,
                )
                .await?,
            );
        }
        self.admission_ceilings = Arc::new(
            super::MongoAdmissionCeilingsStore::handles(
                &self.client.database(&self.database),
                deployment_limit,
                self.initial_settings,
            )
            .with_activation(self.registration_capacity.activation_observation())
            .with_pending_home_reconciliation(pending_home_reconciliation),
        );
        Ok(self)
    }

    pub(crate) fn with_empty_discovery(mut self, enabled: bool) -> Self {
        let policy = super::empty_discovery::Policy::new(enabled);
        Arc::make_mut(&mut self.sandbox_model).empty_discovery = policy.clone();
        Arc::make_mut(&mut self.trigger_definitions).empty_discovery = policy;
        self
    }

    pub(crate) fn worker_observations(&self) -> super::worker_observations::Observations {
        super::worker_observations::Observations::new(self.client.database(&self.database))
    }

    pub(crate) fn with_writer_policy(
        mut self,
        policy: Arc<layer2_core::sandbox::task_experience::TaskExperiencePolicy>,
    ) -> Self {
        Arc::make_mut(&mut self.sandbox_model).writer_policy = policy.clone();
        Arc::make_mut(&mut self.message_feedback).writer_policy = policy;
        self
    }

    #[cfg(test)]
    pub async fn connect(
        uri: &str,
        database: &str,
        deployment: &str,
        auth_encryption_key: &AuthEncryptionKey,
        activity_retention: Duration,
        runtime: (&str, Option<&layer3_adapter::HomeVolumePolicy>),
    ) -> Result<Self, StoreError> {
        Self::connect_with_authority(
            uri,
            database,
            deployment,
            auth_encryption_key,
            activity_retention,
            runtime,
            cma_service_auth::mongodb_authority::MongoAuthorityMode::Isolated,
        )
        .await
    }

    #[cfg(test)]
    pub async fn connect_with_authority(
        uri: &str,
        database: &str,
        deployment: &str,
        auth_encryption_key: &AuthEncryptionKey,
        activity_retention: Duration,
        runtime: (&str, Option<&layer3_adapter::HomeVolumePolicy>),
        authority: cma_service_auth::mongodb_authority::MongoAuthorityMode,
    ) -> Result<Self, StoreError> {
        Self::connect_with_policy(
            uri,
            database,
            deployment,
            auth_encryption_key,
            activity_retention,
            runtime,
            MongoConnectionPolicy {
                authority,
                agent_manager_replicas: false,
                startup_schema: Default::default(),
                shared_observation: false,
                initial_settings: Default::default(),
                released: None,
                runtime_pointer_required: false,
                startup_document_containment: false,
            },
        )
        .await
    }

    pub(crate) async fn connect_with_policy(
        uri: &str,
        database: &str,
        deployment: &str,
        auth_encryption_key: &AuthEncryptionKey,
        activity_retention: Duration,
        runtime: (&str, Option<&layer3_adapter::HomeVolumePolicy>),
        policy: MongoConnectionPolicy,
    ) -> Result<Self, StoreError> {
        let options = connection_options(uri, database).await?;
        let client = Client::with_options(options.clone())
            .map_err(|error| StoreError::Unavailable(format!("connect to MongoDB: {error}")))?;
        super::isolation::replicas::verify(
            &client.database(database),
            policy.authority,
            policy.agent_manager_replicas,
        )
        .await?;
        if policy.shared_observation {
            super::isolation::verify_observation(&client.database(database)).await?;
        }
        let mut stores = Self::open_configured(
            client,
            database,
            deployment,
            auth_encryption_key,
            activity_retention,
            StoreStartup {
                isolated_client_options: Some(options.clone()),
                checkpoint_storage: Arc::new(super::checkpoint_storage::RetiredCheckpointStorage),
                runtime,
                schema: super::schema::StartupObserver::new(policy.startup_schema),
                initial_settings: policy.initial_settings,
                released: policy.released,
                runtime_pointer_required: policy.runtime_pointer_required,
                startup_document_containment: policy.startup_document_containment,
            },
        )
        .await?;
        if policy.agent_manager_replicas {
            Arc::make_mut(&mut stores.sandbox_model).heartbeat_client = Some(
                super::agent_ownership::MongoAgentOwnership::heartbeat_client(options)
                    .map_err(|error| StoreError::Unavailable(error.to_string()))?,
            );
        }
        Ok(stores)
    }

    #[cfg(test)]
    pub(crate) async fn open(
        client: Client,
        database: &str,
        deployment: &str,
        auth_encryption_key: &AuthEncryptionKey,
        activity_retention: Duration,
        checkpoint_storage: Arc<dyn super::CheckpointBlobStore>,
        runtime: (&str, Option<&layer3_adapter::HomeVolumePolicy>),
    ) -> Result<Self, StoreError> {
        let db = client.database(database);
        Self::declare_schema(&db).await?;
        super::sandbox_usage::interval_index::ensure(&db).await?;
        super::budget::initialize_settings(&db, Default::default()).await?;
        let stores = Self::open_configured(
            client,
            database,
            deployment,
            auth_encryption_key,
            activity_retention,
            StoreStartup {
                isolated_client_options: None,
                checkpoint_storage,
                runtime,
                schema: super::schema::StartupObserver::new(Default::default()),
                initial_settings: Default::default(),
                released: None,
                runtime_pointer_required: false,
                startup_document_containment: false,
            },
        )
        .await?;
        Ok(stores)
    }

    async fn open_configured(
        client: Client,
        database: &str,
        deployment: &str,
        auth_encryption_key: &AuthEncryptionKey,
        activity_retention: Duration,
        mut startup: StoreStartup<'_>,
    ) -> Result<Self, StoreError> {
        // Legacy Profile warm records are retained only for cleanup and already
        // claimed runtime recovery. New admissions use the regular Sandbox lifecycle.
        let mut sandbox_model = MongoSandboxStore::open_existing(
            &client,
            database,
            startup.checkpoint_storage,
            &mut startup.schema,
            startup.initial_settings,
            startup.startup_document_containment,
        )
        .await?
        .with_managed_runtime_version(startup.runtime.0.into());
        if let Some(options) = startup.isolated_client_options {
            sandbox_model = sandbox_model.with_isolated_client_options(options);
        }
        let released_runtime = startup.released.clone().unwrap_or_else(|| {
            Arc::new(layer3_adapter::PinnedReleasedRuntime::new(
                startup.runtime.0,
                None,
            ))
        });
        let runtime_pointer = match &startup.released {
            Some(_) => super::released_runtimes::StoreReleasedRuntime::open(
                &client.database(database),
                deployment,
                released_runtime.snapshot(),
                startup.runtime_pointer_required,
            )
            .await?
            .map(Arc::new),
            None => None,
        };
        let (released_runtime, mut sandbox_model) = match &runtime_pointer {
            Some(source) => {
                let mut sandbox_model = sandbox_model;
                sandbox_model.released_lanes = Some(source.lanes.clone());
                (
                    source.clone() as Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
                    sandbox_model,
                )
            }
            None => (released_runtime, sandbox_model),
        };
        sandbox_model = sandbox_model.with_released_runtime(released_runtime.clone());
        let sandbox_model = Arc::new(sandbox_model);
        let db = client.database(database);
        let mut sandbox_profiles = MongoProfileStore::handles(&db);
        sandbox_profiles.startup_document_containment = startup.startup_document_containment;
        let sandbox_profiles = Arc::new(sandbox_profiles);
        let sandbox_credentials = Arc::new(MongoSandboxCredentialStore::handles(
            &db,
            deployment,
            auth_encryption_key,
        )?);
        let trigger_definitions = Arc::new(
            MongoTriggerDefinitionStore::handles(&db, sandbox_profiles.clone())
                .with_initial_settings(startup.initial_settings),
        );
        let auth = Arc::new(MongoAuthStore::handles(
            &db,
            deployment,
            auth_encryption_key,
        )?);
        let codex_subscriptions = Arc::new(super::MongoSubscriptionStore::handles(
            &db,
            deployment,
            auth_encryption_key,
        )?);
        let activity = Arc::new(
            crate::store::activity::open_with_schema(
                &client,
                database,
                activity_retention,
                &mut startup.schema,
            )
            .await?,
        );
        let users = Arc::new(MongoUserDirectoryStore::handles(&db));
        let legal_consents = Arc::new(super::legal_consents::MongoLegalConsentStore::new(&db));
        let settings = Arc::new(MongoPlatformSettingsStore::handles(
            &db,
            startup.initial_settings,
        ));
        let admission_control = Arc::new(MongoAdmissionControlStore::handles(
            &db,
            startup.initial_settings,
        ));
        let registration_capacity = Arc::new(
            super::MongoRegistrationCapacityStore::open_existing(
                &db,
                false,
                startup.initial_settings,
            )
            .await?,
        );
        let admission_ceilings = Arc::new(
            super::MongoAdmissionCeilingsStore::handles(&db, 0, startup.initial_settings)
                .with_activation(registration_capacity.activation_observation()),
        );
        let operations = Arc::new(MongoOperationStore::handles(&db));
        let mut agent_lifecycle = super::MongoAgentLifecycleStore::handles(&db);
        agent_lifecycle.released_lanes =
            runtime_pointer.as_ref().map(|source| source.lanes.clone());
        let agent_lifecycle = Arc::new(agent_lifecycle);
        let bot_setups = Arc::new(super::bot_setups::MongoBotSetupStore::handles(
            &db,
            deployment,
            auth_encryption_key,
        )?);
        let bots = Arc::new(super::bots::MongoBotStore::handles(&db));
        let bot_setup_contexts = Arc::new(
            super::bot_setup_contexts::MongoBotSetupContextStore::handles(
                &db,
                deployment,
                auth_encryption_key,
            )?,
        );
        let event_workers = Arc::new(super::event_workers::MongoEventWorkerProfileStore::handles(
            &db,
        ));
        let message_feedback = Arc::new(
            super::message_feedback::MongoMessageFeedbackStore::handles(&db),
        );
        let sandbox_colors = Arc::new(super::sandbox_colors::MongoSandboxColorStore::handles(&db));
        let document_artifacts = Arc::new(
            crate::composition::document_persistence::document_store(db.clone()),
        );
        let account_deletions =
            Arc::new(super::account_deletions::MongoAccountDeletionStore::from_database(&db));
        let request_limits = Arc::new(super::request_limits::MongoRequestLimits::handles(&db));
        let stores = Self {
            released_runtime,
            runtime_pointer,
            account_deletions,
            request_limits,
            document_artifacts,
            message_feedback,
            sandbox_colors,
            event_workers,
            bot_setups,
            bot_setup_contexts,
            bots,
            sandbox_model,
            sandbox_profiles,
            sandbox_credentials,
            trigger_definitions,
            auth,
            codex_subscriptions,
            activity,
            users,
            legal_consents,
            settings,
            admission_control,
            admission_ceilings,
            registration_capacity,
            operations,
            agent_lifecycle,
            client,
            database: database.to_owned(),
            initial_settings: startup.initial_settings,
        };
        stores.ping().await?;
        Ok(stores)
    }

    pub async fn ping(&self) -> Result<(), StoreError> {
        readiness::check(&self.client.database(&self.database)).await
    }
}

#[cfg(test)]
#[path = "mongo_options_tests.rs"]
mod options_tests;

struct StoreStartup<'a> {
    isolated_client_options: Option<mongodb::options::ClientOptions>,
    checkpoint_storage: Arc<dyn super::CheckpointBlobStore>,
    runtime: (&'a str, Option<&'a layer3_adapter::HomeVolumePolicy>),
    schema: super::schema::StartupObserver,
    initial_settings: super::settings_defaults::InitialSettings,
    released: Option<Arc<dyn layer3_adapter::ReleasedRuntimeSource>>,
    runtime_pointer_required: bool,
    startup_document_containment: bool,
}
