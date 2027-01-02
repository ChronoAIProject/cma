//! Shared MongoDB boundary for the fresh sandbox-model schema.
use cma_core_store::credit_standing::{
    CreditAdmission, CreditPreflight, CreditStart, OwnerCreditStanding,
};
use layer2_core::{StoreError, SubjectId};
use mongodb::bson::{doc, Document};
use mongodb::error::Error;
use mongodb::{Client, Collection};
use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;

#[cfg(test)]
use crate::agent_manager::shard_router::DispatchFixture;
use crate::agent_manager::shard_router::DispatchRouting;

mod credit_standing;
pub(in crate::store) use credit_standing::credit_result;
mod handles;
mod isolated;
#[cfg(test)]
pub(in crate::store) mod runtime_credit_fixture;
pub(super) use cma_core_store::sandbox_storage::{
    i64_field_matches, nullable, read_record, record_bson, require_transaction_topology,
    require_version, signed, string_field_matches, unsigned, SANDBOX_SESSIONS,
};

use super::durability::majority_collection;
use super::MongoCheckpointObjectStore;

pub(super) use cma_core_store::transaction_terminal::publication::{
    abort_with_acknowledgment, commit_transaction_with_refusal, confirm_precommit_abort,
    start_read_first_transaction, start_transaction_with_phase, PrecommitRefusal, WorkFenceAbort,
};
pub(crate) use cma_core_store::transaction_terminal::publication::{
    commit_transaction, start_transaction, CommitOutcome,
};
pub(super) use cma_kit_mongo::retry::transient_retry_delay;
#[cfg(test)]
use cma_kit_mongo::transactions::acknowledged_abort_reply;
pub(super) use cma_kit_mongo::transactions::is_transaction_write_conflict;
pub(crate) use cma_kit_mongo::transactions::{
    is_confirmed_body_retry, is_duplicate_key, is_transient,
};

/// Commit a checkpoint and count each unknown result in the open commit record.
pub(super) async fn commit_checkpoint(session: &mut mongodb::ClientSession) -> CommitOutcome {
    cma_core_store::transaction_terminal::publication::commit_observed(session, || {
        crate::telemetry::agent_output::terminal::commit_retry(
            layer3_adapter::terminal_observation::Outcome::UnknownCommit,
        );
    })
    .await
}

#[cfg(test)]
#[path = "sandbox_mongo_transactions_tests.rs"]
mod transactions_tests;

pub use super::profile_mongo::MongoProfileStore;
pub(super) use super::schema::DOCUMENT_SCHEMA_VERSION;

pub(crate) use cma_core_store::sandbox_storage::retirement_receipt::TRANSACTION_ATTEMPTS;
const RECONCILIATION_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_PENDING_RECONCILIATIONS: usize = 16;
static RECONCILIATION_SLOTS: Semaphore = Semaphore::const_new(MAX_PENDING_RECONCILIATIONS);

pub(super) use cma_core_store::{AGENTS, AGENT_COMMANDS, AGENT_COMMAND_ORDERS};

pub(super) const SANDBOXES: &str = "sandboxes";
pub(super) const WORKSPACES: &str = "workspaces";
pub(super) const WORKTREES: &str = "worktrees";
pub(super) const AGENT_REUSE_BINDINGS: &str = "agent_reuse_bindings";
pub(super) const AGENT_LOG: &str = "agent_log";
pub(super) const AGENT_ARTIFACTS: &str = "agent_artifacts";
pub(super) const SANDBOX_CONTROLS: &str = "sandbox_controls";
pub(super) const COMMAND_AUTHORIZATION_AUDITS: &str = "command_authorization_audits";
pub(super) const RESOURCE_POLICIES: &str = "resource_policies";
pub(super) const RESOURCE_SHARE_COMMANDS: &str = "resource_share_commands";
pub(super) const RESOURCE_SHARES: &str = "resource_shares";
pub(super) const SANDBOX_EVENTS: &str = "sandbox_events";
pub(super) const SANDBOX_ADMISSIONS: &str = "sandbox_admissions";
pub(super) const CHECKPOINTS: &str = "checkpoints";
pub(super) const AGENT_PROFILES: &str = "agent_profiles";
pub(super) const AGENT_PROFILE_REVISIONS: &str = "agent_profile_revisions";
pub(super) const WORKSPACE_PROFILES: &str = "workspace_profiles";
pub(super) const WORKSPACE_PROFILE_REVISIONS: &str = "workspace_profile_revisions";
pub(super) const SANDBOX_PROFILES: &str = "sandbox_profiles";
pub(super) const SANDBOX_PROFILE_REVISIONS: &str = "sandbox_profile_revisions";
pub(super) use super::legacy_schema::WARM_SANDBOXES;
pub(super) const SANDBOX_BILLING: &str = "sandbox_billing_state";

use cma_core_store::sandbox_storage::collections::{
    sandbox_startup_collections, StartupCollectionNames,
};

const SANDBOX_COLLECTIONS: &[&str] = &sandbox_startup_collections(&StartupCollectionNames {
    settings: super::settings::SETTINGS,
    budget: super::budget::COLLECTION,
    schema_floor: super::work_schema::floor::COLLECTION,
    credential_issuance: super::sandbox_credentials::issuance::COLLECTION,
    workspaces: WORKSPACES,
    worktrees: WORKTREES,
    access_tools: super::agent_access_tools::COLLECTION,
    access_requests: super::agent_access_requests::COLLECTION,
    reuse_bindings: AGENT_REUSE_BINDINGS,
    first_messages: super::trigger_first_messages::COLLECTION,
    agent_log: AGENT_LOG,
    agent_artifacts: AGENT_ARTIFACTS,
    media_uploads: super::media_uploads::COLLECTION,
    sandbox_controls: SANDBOX_CONTROLS,
    resource_policies: RESOURCE_POLICIES,
    resource_shares: RESOURCE_SHARES,
    share_commands: RESOURCE_SHARE_COMMANDS,
    usage_states: super::sandbox_usage::STATES,
    usage_events: super::sandbox_usage::EVENTS,
    sandbox_billing: SANDBOX_BILLING,
    sandbox_admissions: SANDBOX_ADMISSIONS,
    checkpoints: CHECKPOINTS,
    warm_sandboxes: WARM_SANDBOXES,
    native_prepared: super::native_prepared::COLLECTION,
});

/// One adapter implements every sandbox-model port so cross-port operations
/// share a client session and therefore a real Mongo transaction.
#[derive(Clone)]
pub struct MongoSandboxStore {
    core: cma_core_store::CoreStore,
    pub(super) notice_publication:
        Option<Arc<dyn cma_core_store::notice_publication::NoticePublicationSink>>,
    sandbox_admission_routing: Arc<OnceLock<DispatchRouting>>,
    credit_standing: Arc<OnceLock<Arc<dyn OwnerCreditStanding>>>,
    pub(super) sandbox_post_commit_wake:
        Arc<OnceLock<crate::agent_manager::relay::WakeAfterCommit>>,
    pub(crate) missing_runtime_stop_enabled: bool,
    pub(super) creation_writer_epoch: Option<String>,
    pub(super) usage_capture: Option<super::sandbox_usage_export::CaptureStore>,
    pub(super) startup_document_containment: bool,
    pub(super) initial_settings: super::settings_defaults::InitialSettings,
    pub(super) agent_inspection_parking: bool,
    pub(super) ownership_retry_hints_enabled: bool,
    #[cfg(test)]
    pub(super) ownership_retry_hint_now: Option<mongodb::bson::DateTime>,
    pub(super) empty_discovery: super::empty_discovery::Policy,
    pub(super) agent_connection_observations:
        Option<std::sync::Arc<super::agent_connection_observations::Observations>>,
    pub(super) segment_logs: super::agent_log_segments::SegmentCollections,
    pub(super) source_keys_index_verified: Arc<std::sync::atomic::AtomicBool>,
    pub(super) global_sandbox_limit: u16,
    pub(super) public_owner_sandbox_limit: Option<std::num::NonZeroU16>,
    pub(super) guild_launch: cma_trigger::guild_shares::launch::GuildLaunchPolicy,
    #[cfg(test)]
    pub(super) request_budget_clock: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    pub(super) runtime_migration_enabled: bool,
    pub(super) runtime_migration_verifier:
        Option<std::sync::Arc<layer2_core::sandbox::RuntimeActivityVerifier>>,
    pub(super) runtime_migration_authority:
        Option<std::sync::Arc<dyn layer2_core::sandbox::RuntimeMigrationAuthority>>,
    pub(super) renewable_work: bool,
    pub(super) workspace_authority_retry: bool,
    pub(super) workspace_renewal_fence_reuse: bool,
    pub(super) segment_adoption_enabled: bool,
    pub(super) bounded_approval_reads: bool,
    pub(super) runtime_loss_bounded_proof_enabled: bool,
    pub(super) bounded_close_retries: bool,
    pub(super) retry_single_marker_enabled: bool,
    pub(super) retry_audits:
        std::sync::Arc<super::agent_worker_transaction::retry_audit::RetryAudits>,
    pub(super) scan_cooperation: super::cooperative_budget::Policy,
    pub(super) fleet_log_activation: std::sync::Arc<super::agent_log_integrity::fleet::Activation>,
    pub(super) bounded_admission_agents: std::collections::BTreeSet<layer2_core::AgentId>,
    pub(super) platform_counter_shards: bool,
    pub(super) bounded_title_reads: bool,
    pub(super) title_effect_custody: bool,
    pub(super) bounded_transcript_reads: bool,
    pub(super) bounded_usage_reads: bool,
    pub(super) access_snapshot_session: bool,
    pub(super) resource_list_batch_reads: bool,
    pub(super) sandbox_agent_projection: bool,
    pub(super) runtime_policy: Option<std::sync::Arc<cma_runtime_policy::SnapshotCell>>,
    pub(super) sandbox_snapshot_reads: bool,
    pub(super) sandbox_batched_reads: bool,
    pub(super) bounded_response_reads: bool,
    pub(super) active_log_proofs: bool,
    pub(super) legacy_answer_proofs: bool,
    pub(crate) writer_policy:
        std::sync::Arc<layer2_core::sandbox::task_experience::TaskExperiencePolicy>,
    pub(super) bindings: super::bindings::BindingCollections,
    pub(super) client: Client,
    pub(super) heartbeat_client: Option<Client>,
    pub(super) transaction_quarantine: Arc<super::transaction_terminal::QuarantineCapacity>,
    pub(super) checkpoint_objects: MongoCheckpointObjectStore,
    pub(super) sandboxes: Collection<Document>,
    pub(super) lifecycle_operations: Collection<Document>,
    pub(super) sandbox_sessions: Collection<Document>,
    pub(super) strict_inactivity_session_evidence: bool,
    pub(super) workspaces: Collection<Document>,
    pub(super) bounded_inactivity_legacy_log: bool,
    pub(super) inactivity_log_preparation: std::sync::Arc<tokio::sync::Semaphore>,
    pub(super) worktrees: Collection<Document>,
    pub(super) agents: Collection<Document>,
    pub(super) agent_writes: std::sync::Arc<super::agent_write_coordination::AgentWrites>,
    pub(super) agent_control_write_coordination: bool,
    pub(crate) agent_ownership: Option<std::sync::Arc<super::agent_ownership::MongoAgentOwnership>>,
    pub(super) agent_manager_instance: Option<String>,
    pub(super) platform: std::sync::Arc<super::platform_write_coordination::PlatformState>,
    pub(super) agent_access_tools: Collection<Document>,
    pub(super) agent_access_requests: Collection<Document>,
    pub(super) agent_reuse_bindings: Collection<Document>,
    pub(super) agent_log: Collection<Document>,
    pub(super) suggestions: Collection<Document>,
    pub(crate) suggestion_control: Option<crate::store::suggestion_control::SuggestionControl>,
    pub(super) agent_creation_provenance: Collection<Document>,
    pub(super) agent_channel_usage: Collection<Document>,
    pub(super) channel_usage_events: Collection<Document>,
    pub(super) agent_commands: Collection<Document>,
    pub(super) model_budget: Collection<Document>,
    pub(super) budget_settings: Collection<Document>,
    pub(super) agent_artifacts: Collection<Document>,
    pub(super) media_uploads: Collection<Document>,
    pub(super) sandbox_controls: Collection<Document>,
    pub(super) command_authorization_audits: Collection<Document>,
    pub(super) agent_command_orders: Collection<Document>,
    pub(super) resource_policies: Collection<Document>,
    pub(super) resource_share_commands: Collection<Document>,
    pub(super) resource_shares: Collection<Document>,
    pub(super) sandbox_events: Collection<Document>,
    pub(super) sandbox_usage: Collection<Document>,
    pub(super) sandbox_usage_events: Collection<Document>,
    pub(super) sandbox_billing: Collection<Document>,
    pub(super) sandbox_admissions: Collection<Document>,
    pub(super) checkpoints: Collection<Document>,
    pub(super) sandbox_profiles: Collection<Document>,
    pub(super) warm_sandboxes: Collection<Document>,
    pub(super) native_prepared: Collection<Document>,
    #[cfg(test)]
    pub(super) warm_runtime_version: Option<String>,
    pub(super) managed_runtime_version: Option<String>,
    pub(crate) runtime_image_origin_enabled: bool,
    pub(crate) fresh_machine_image_origin_enabled: bool,
    pub(crate) managed_machine_updates: crate::config::ManagedMachineUpdates,
    pub(crate) desktop_verified_runtime_image: Option<String>,
    pub(crate) prepared_guidance: &'static str,
    pub(super) managed_machine_runtime_version: Option<String>,
    /// The process's released-default authority. When set it supersedes the
    /// two fixed pins above, which remain only for store fixtures.
    pub(super) released: Option<std::sync::Arc<dyn layer3_adapter::ReleasedRuntimeSource>>,
    pub(super) released_lanes: Option<super::released_runtimes::MongoReleasedRuntimes>,
    #[cfg(test)]
    pub(super) warm_home_policy: Option<layer3_adapter::HomeVolumePolicy>,
    /// Committed prepared consumptions for the lane's PreparedBuffer worker.
    pub(crate) prepared_consumptions: std::sync::Arc<super::native_prepared::PreparedConsumptions>,
    pub(super) prepared_health:
        Arc<OnceLock<crate::sandbox::native_prepared::PreparedReservationRunner>>,
    // Coalesced process-local hints; durable discovery owns recovery and authority.
    pub(crate) sandbox_admitted: std::sync::Arc<tokio::sync::Notify>,
    pub(crate) sandbox_retry_wake: std::sync::Arc<crate::sandbox::RetryWake>,
    pub(crate) access_admitted: std::sync::Arc<tokio::sync::Notify>,
    pub(crate) agent_admitted: std::sync::Arc<tokio::sync::Notify>,
    pub(crate) agent_command_admitted: Option<std::sync::Arc<tokio::sync::Notify>>,
    // Broadcast to already leased parent waiters without consuming scheduler hints.
    pub(crate) agent_parent_ready: std::sync::Arc<tokio::sync::Notify>,
    pub(crate) agent_turn_terminal: tokio::sync::broadcast::Sender<layer2_core::AgentId>,
}

impl MongoSandboxStore {
    pub(crate) fn core(&self) -> &cma_core_store::CoreStore {
        &self.core
    }

    // formal: no decision — Store the optional transaction sink supplied by composition.
    pub(crate) fn with_notice_publication(
        mut self,
        sink: Arc<dyn cma_core_store::notice_publication::NoticePublicationSink>,
    ) -> Self {
        self.notice_publication = Some(sink);
        self
    }

    pub(crate) fn install_credit_standing(
        &self,
        standing: Arc<dyn OwnerCreditStanding>,
    ) -> Result<(), &'static str> {
        self.credit_standing
            .set(standing)
            .map_err(|_| "credit standing was already installed")
    }

    pub(in crate::store) fn credit_standing(&self) -> Option<&dyn OwnerCreditStanding> {
        self.credit_standing.get().map(Arc::as_ref)
    }

    pub(in crate::store) async fn credit_preflight(
        &self,
        payer: &SubjectId,
        start: CreditStart,
    ) -> mongodb::error::Result<Option<CreditPreflight>> {
        match self.credit_standing() {
            Some(standing) => standing.preflight(payer, start).await.map(Some),
            None => Ok(None),
        }
    }

    pub(in crate::store) async fn read_credit_admission(
        &self,
        session: &mut mongodb::ClientSession,
        payer: &SubjectId,
        preflight: Option<&CreditPreflight>,
    ) -> mongodb::error::Result<CreditAdmission> {
        let Some(standing) = self.credit_standing() else {
            return Ok(CreditAdmission::Allowed);
        };
        let Some(preflight) = preflight else {
            return Ok(CreditAdmission::Unavailable);
        };
        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
        let now_ms = u64::try_from(now_ms).map_err(mongodb::error::Error::custom)?;
        standing
            .read_admission_in_session(session, payer, preflight, now_ms)
            .await
    }
}

impl MongoSandboxStore {
    pub(crate) fn install_sandbox_admission_routing(
        &self,
        routing: DispatchRouting,
    ) -> Result<(), &'static str> {
        self.sandbox_admission_routing
            .set(routing)
            .map_err(|_| "Sandbox admission routing is already installed")
    }

    pub(crate) fn sandbox_admission_routing(&self) -> Option<&DispatchRouting> {
        self.sandbox_admission_routing.get()
    }

    pub(crate) fn install_post_commit_wake(
        &self,
        wake: crate::agent_manager::relay::WakeAfterCommit,
    ) -> Result<(), &'static str> {
        self.sandbox_post_commit_wake
            .set(wake)
            .map_err(|_| "Sandbox post-commit wake is already installed")
    }

    pub(crate) fn notify_sandbox_admitted(&self, sandbox_id: &layer2_core::SandboxId) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.committed(sandbox_id, crate::agent_manager::relay::WorkKind::Sandbox);
        } else {
            self.sandbox_admitted.notify_one();
        }
    }

    pub(crate) fn notify_workspace_admitted(&self, sandbox_id: &layer2_core::SandboxId) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.committed(sandbox_id, crate::agent_manager::relay::WorkKind::Workspace);
        }
    }

    pub(crate) fn notify_agent_admitted(&self, sandbox_id: &layer2_core::SandboxId) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.committed(sandbox_id, crate::agent_manager::relay::WorkKind::Agent);
        } else {
            self.agent_admitted.notify_one();
        }
    }

    pub(crate) fn notify_outbox_committed(&self, sandbox_id: &layer2_core::SandboxId) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.outbox_committed(sandbox_id.as_str());
        }
    }

    #[cfg(test)]
    pub(crate) fn install_sandbox_admission_routing_fixture(&self) -> Result<(), &'static str> {
        self.install_sandbox_admission_routing(DispatchRouting::fixture())
    }

    pub(crate) fn with_managed_runtime_version(mut self, version: String) -> Self {
        self.managed_runtime_version = Some(version);
        self
    }

    pub(crate) fn with_released_runtime(
        mut self,
        released: std::sync::Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
    ) -> Self {
        self.released = Some(released);
        self
    }

    /// The current release of both lanes, captured once.
    // formal: blocked — Capture the installed release once or build the bootstrap view from the configured pins. | layer3_adapter::ReleasedRuntimeSource and ReleasedRuntime | select_released_snapshot keeps the published view whole or supplies the original two bootstrap pins. | store::sandbox_mongo::handles::tests::new_work_uses_the_published_release_with_the_bootstrap_pin_as_fallback
    pub(crate) fn released_runtime(&self) -> layer3_adapter::ReleasedRuntime {
        let published = self.released.as_deref().map(|source| source.snapshot());
        match cma_pools::select_released_snapshot(
            published,
            self.managed_runtime_version.as_deref(),
            self.managed_machine_runtime_version.as_deref(),
        ) {
            cma_pools::ReleasedRuntimeChoice::Published(released) => released,
            cma_pools::ReleasedRuntimeChoice::Bootstrap { agent, machine } => {
                layer3_adapter::ReleasedRuntime {
                    revision: 0,
                    agent: agent.to_owned(),
                    machine: machine.map(str::to_owned),
                    lane_revisions: None,
                }
            }
        }
    }

    /// The current agent-lane release for new managed work.
    // formal: blocked — Capture the installed source once and return its Agent image or the configured pin. | layer3_adapter::ReleasedRuntimeSource | select_managed_agent_release preserves the exact published image and keeps a missing bootstrap pin absent. | store::sandbox_mongo::handles::tests::new_work_uses_the_published_release_with_the_bootstrap_pin_as_fallback
    pub(crate) fn managed_agent_release(&self) -> Option<String> {
        let published = self
            .released
            .as_deref()
            .map(|source| source.snapshot().agent);
        cma_pools::select_managed_agent_release(published, self.managed_runtime_version.as_deref())
    }

    pub(crate) fn with_agent_control_write_coordination(mut self, enabled: bool) -> Self {
        self.agent_control_write_coordination = enabled;
        self
    }

    pub(crate) fn with_bounded_inactivity_legacy_log(mut self, enabled: bool) -> Self {
        self.bounded_inactivity_legacy_log = enabled;
        self
    }

    pub(crate) fn with_strict_inactivity_session_evidence(mut self, enabled: bool) -> Self {
        self.strict_inactivity_session_evidence = enabled;
        self
    }

    #[cfg(test)]
    pub(crate) async fn open(client: &Client, name: &str) -> Result<Self, StoreError> {
        Self::open_with_storage(client, name, super::checkpoint_storage::test_storage(name)).await
    }

    #[cfg(test)]
    pub(super) async fn open_with_storage(
        client: &Client,
        name: &str,
        objects: std::sync::Arc<dyn super::CheckpointBlobStore>,
    ) -> Result<Self, StoreError> {
        Self::open_with_schema(
            client,
            name,
            objects,
            &mut super::schema::StartupObserver::new(Default::default()),
            Default::default(),
            false,
        )
        .await
    }

    #[cfg(test)]
    pub(super) async fn open_with_schema(
        client: &Client,
        name: &str,
        objects: std::sync::Arc<dyn super::CheckpointBlobStore>,
        observer: &mut super::schema::StartupObserver,
        initial_settings: super::settings_defaults::InitialSettings,
        startup_document_containment: bool,
    ) -> Result<Self, StoreError> {
        let database = client.database(name);
        require_transaction_topology(&database).await?;
        super::schema::ensure_collections(&database, SANDBOX_COLLECTIONS).await?;
        super::schema::verify_existing_collections(&database, SANDBOX_COLLECTIONS).await?;
        let checkpoint_objects =
            MongoCheckpointObjectStore::open_with_storage(client, name, objects).await?;
        let bindings = super::bindings::BindingCollections::open(&database, observer).await?;
        let mut store = Self::handles(client, name, checkpoint_objects, bindings, initial_settings);
        store.startup_document_containment = startup_document_containment;
        super::budget::initialize_settings(&database, initial_settings).await?;
        store.seed_platform_enabled_hint().await;
        store.prepare_indexes().await?;
        super::sandbox_usage::interval_index::ensure(&database).await?;
        tracing::info!(database = name, "sandbox-model Mongo store ready");
        Ok(store)
    }

    pub(super) async fn open_existing(
        client: &Client,
        name: &str,
        objects: Arc<dyn super::CheckpointBlobStore>,
        observer: &mut super::schema::StartupObserver,
        initial_settings: super::settings_defaults::InitialSettings,
        startup_document_containment: bool,
    ) -> Result<Self, StoreError> {
        let database = client.database(name);
        require_transaction_topology(&database).await?;
        super::schema::verify_existing_collections(&database, SANDBOX_COLLECTIONS).await?;
        let checkpoint_objects = MongoCheckpointObjectStore::handles(client, name, objects);
        let bindings = super::bindings::BindingCollections::open(&database, observer).await?;
        let mut store = Self::handles(client, name, checkpoint_objects, bindings, initial_settings);
        store.startup_document_containment = startup_document_containment;
        store.seed_platform_enabled_hint().await;
        Ok(store)
    }

    pub(super) async fn prepare_schema(database: &mongodb::Database) -> Result<(), StoreError> {
        super::schema::ensure_collections(database, SANDBOX_COLLECTIONS).await?;
        MongoCheckpointObjectStore::prepare_schema(database).await?;
        Self::audit_handles(database.client(), database.name())
            .prepare_indexes()
            .await
    }

    async fn prepare_indexes(&self) -> Result<(), StoreError> {
        let store = self;
        super::sandboxes::ensure_indexes(&store.sandboxes).await?;
        super::sandbox_sessions::ensure_indexes(&store.sandbox_sessions).await?;
        super::sandbox_usage::ensure_indexes(store).await?;
        super::sandbox_billing::ensure_indexes(&store.sandbox_billing).await?;
        super::workspaces::ensure_indexes(&store.workspaces).await?;
        super::worktrees::ensure_indexes(&store.worktrees).await?;
        super::agents::ensure_indexes(&store.agents).await?;
        super::agent_access_requests::ensure_indexes(store).await?;
        crate::store::schema::startup_indexes(
            &store.agent_access_tools,
            [mongodb::IndexModel::builder()
                .keys(doc! {"agent_id": 1, "record.conversation": 1})
                .build()],
        )
        .await
        .map_err(|error| unavailable("Agent access tool index", error))?;
        super::trigger_first_messages::ensure_indexes(store).await?;
        super::agent_log::ensure_indexes(&store.agent_log).await?;
        super::agent_task_status::ensure_indexes(&store.agent_log).await?;
        super::suggestions::ensure_indexes(&store.suggestions).await?;
        super::agent_channel_usage::ensure_indexes(&store.channel_usage_events).await?;
        super::agent_commands::ensure_indexes(&store.agent_commands).await?;
        super::sandbox_controls::ensure_indexes(&store.sandbox_controls).await?;
        super::agent_commands::audit::ensure_indexes(&store.command_authorization_audits).await?;
        super::resource_access::ensure_indexes(store).await?;
        super::resource_access::ensure_artifact_indexes(&store.agent_artifacts).await?;
        super::sandbox_events::ensure_indexes(&store.sandbox_events).await?;
        super::checkpoints::ensure_indexes(&store.checkpoints).await?;
        super::legacy_schema::declare_warm_sandboxes(&store.warm_sandboxes).await?;
        super::native_prepared::ensure_indexes(&store.native_prepared).await?;
        Ok(())
    }
}

/// Bound reconciliation without cancelling a Mongo driver future mid-command.
pub(super) async fn wait_for_reconciliation<F, T>(
    context: &'static str,
    future: F,
) -> Result<T, String>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    wait_for_reconciliation_with_deadline(context, RECONCILIATION_TIMEOUT, future).await
}

async fn wait_for_reconciliation_with_deadline<F, T>(
    context: &'static str,
    deadline: Duration,
    future: F,
) -> Result<T, String>
where
    F: Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    let permit = RECONCILIATION_SLOTS.try_acquire().map_err(|_| {
        format!(
            "{context} cannot start while {MAX_PENDING_RECONCILIATIONS} prior reconciliations remain pending"
        )
    })?;
    let mut task = tokio::spawn(crate::telemetry::agent_output::inherit_commands(
        async move {
            let _permit = permit;
            future.await
        },
    ));
    match tokio::time::timeout(deadline, &mut task).await {
        Ok(Ok(result)) => Ok(result),
        Ok(Err(error)) => {
            tracing::error!(
                context,
                panicked = error.is_panic(),
                "reconciliation task terminated"
            );
            Err(format!("{context} task terminated before completion"))
        }
        Err(_) => {
            tracing::warn!(
                context,
                deadline_seconds = deadline.as_secs(),
                "reconciliation exceeded its deadline and will finish in the background"
            );
            tokio::spawn(async move {
                match task.await {
                    Ok(_) => tracing::info!(context, "timed-out reconciliation finished"),
                    Err(error) => tracing::error!(
                        context,
                        panicked = error.is_panic(),
                        "timed-out reconciliation task terminated"
                    ),
                }
            });
            Err(format!(
                "{context} exceeded its {} second deadline",
                deadline.as_secs()
            ))
        }
    }
}

pub(super) fn unavailable(context: &str, error: Error) -> StoreError {
    StoreError::Unavailable(format!("{context}: {error}"))
}

#[cfg(test)]
#[path = "sandbox_mongo_tests.rs"]
mod tests;
