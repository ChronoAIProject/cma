//! Assembled control-plane services and worker handles.
use super::*;
use axum::Router;

use crate::outbox::worker::{OutboxDependencies, OutboxWorker};
#[cfg(test)]
mod openapi;

pub(super) type ProviderVerification =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send>>;

pub(crate) enum StartupComposition {
    Execution(Box<ControlPlaneComposition>),
    ReleaseQuarantined(
        Router,
        Option<Arc<crate::store::creation_outcomes::CreationOutcomes>>,
    ),
}

impl StartupComposition {
    pub(crate) async fn build(
        config: &Config,
        #[cfg(feature = "qualification-hooks")] qualification: Option<cma_qualification::Registry>,
    ) -> Result<Self, String> {
        let incarnation = uuid::Uuid::new_v4();
        let worker_holder = if config.agent_manager_replicas.is_some() {
            incarnation.to_string()
        } else {
            format!("{}:{incarnation}", config.deployment_id)
        };
        let stores = stores::connect(config, &worker_holder).await?;
        if stores
            .runtime_pointer
            .as_ref()
            .is_some_and(|source| source.is_quarantined())
        {
            return runtime_quarantine::compose(config, stores)
                .await
                .map(|(router, outcomes)| Self::ReleaseQuarantined(router, outcomes));
        }
        Ok(Self::Execution(Box::new(
            ControlPlaneComposition::assemble(
                config,
                stores,
                worker_holder,
                #[cfg(feature = "qualification-hooks")]
                qualification,
            )
            .await?,
        )))
    }
}

type CreationDispatcher = (
    Arc<crate::agent_lifecycle::InlineAgentLifecycle>,
    tokio::sync::mpsc::Receiver<layer2_core::SubjectId>,
);

pub(crate) struct ControlPlaneComposition {
    pub(super) provider_verification: Vec<ProviderVerification>,
    pub creation_outcomes: Option<Arc<crate::store::creation_outcomes::CreationOutcomes>>,
    pub document_reclaimer: Option<crate::document_artifacts::ReclamationWorker>,
    pub account_erasure: Option<super::account_erasure::AccountErasure>,
    pub guild_launch_ending: Option<super::guild_shares::GuildLaunchEndingWorker>,
    pub account_notices: Option<super::account_notices::AccountNoticeWorker>,
    pub notification_order: Option<cma_notifications::store::NotificationCommitOrder>,
    pub credit_refresh: Option<super::credit_standing::CreditRefreshWorker>,
    pub guild_work: super::guild_work::GuildWorkers,
    pub router: Router,
    pub agent_manager: Option<Arc<crate::agent_manager::AgentManager>>,
    pub agent_relay: Option<Arc<crate::agent_manager::relay::Relay>>,
    pub concurrency_settings: Arc<crate::store::MongoPlatformSettingsStore>,
    pub runtime_switch_refresh: Option<crate::runtime_policy::Refresh>,
    pub shard_router: Arc<crate::agent_manager::shard_router::ShardRouter>,
    pub(super) shard_membership: Option<agent_manager::ShardMembership>,
    pub(super) creation_dispatcher: Option<CreationDispatcher>,
    pub(super) outbox: Option<OutboxDependencies>,
    pub activity_worker: Option<crate::activity::queue::ActivityWorker>,
    pub workers: crate::worker_supervision::Workers,
    pub worker_observations: crate::store::worker_observations::Observations,
    pub bindings: bindings::BindingComposition,
    pub bots: Option<bots::BotComposition>,
    pub actor_continuations: Option<Arc<crate::bot_setups::ActorContinuationWorker>>,
    pub auth: Arc<AuthState>,
    pub launch_scheduler: crate::trigger::LaunchScheduler,
    pub provenance_backfill: crate::sandbox::AgentProvenanceBackfill,
    pub usage: crate::usage_billing::UsageWorkers,
    pub usage_metrics: crate::sandbox_metrics::MetricsWorkers,
    pub command_scheduler: crate::commands::CommandScheduler,
    pub sandbox_control_scheduler: crate::commands::SandboxControlScheduler,
    pub sandbox_lifecycle: SandboxLifecycleComposition,
    pub(super) warm_pool_v2: Option<warm_pool_v2::WarmPoolV2Composition>,
    pub runtime_pointer: Option<Arc<crate::runtime_pointer::RuntimePointerController>>,
    pub agent_access_worker: crate::agent_access_worker::AgentAccessWorker,
}

impl ControlPlaneComposition {
    pub(crate) async fn initialize_provider(
        &mut self,
        shutdown: &mut crate::shutdown::ShutdownCoordinator,
    ) -> Result<(), String> {
        self.start_shard_membership(shutdown);
        for verification in self.provider_verification.drain(..) {
            verification.await?;
        }
        Ok(())
    }

    pub(crate) fn start_lifecycle_generation(
        &mut self,
        shutdown: &mut crate::shutdown::ShutdownCoordinator,
    ) {
        self.start_shard_membership(shutdown);
        if let Some((dispatcher, sign_ins)) = self.creation_dispatcher.take() {
            dispatcher.resume_pending_with_sign_ins(sign_ins);
        }
        if let Some(v2) = self.warm_pool_v2.take() {
            if let Some(outbox) = &mut self.outbox {
                outbox.pool_claim_cleanup = Some(v2.cleanup_effects());
            }
            v2.spawn(shutdown);
        }
        Self::register_outbox_worker(&mut self.outbox, shutdown, OutboxWorker::spawn);
    }

    fn start_shard_membership(&mut self, shutdown: &mut crate::shutdown::ShutdownCoordinator) {
        if let Some(membership) = self.shard_membership.take() {
            membership.register(shutdown);
        }
    }

    /// Consume the prepared worker once so a repeated start cannot register it again.
    pub(super) fn register_outbox_worker(
        outbox: &mut Option<OutboxDependencies>,
        shutdown: &mut crate::shutdown::ShutdownCoordinator,
        spawn: impl FnOnce(
            OutboxDependencies,
            tokio::sync::watch::Receiver<bool>,
        ) -> tokio::task::JoinHandle<()>,
    ) {
        if let Some(dependencies) = outbox.take() {
            let handle = spawn(dependencies, shutdown.subscribe());
            shutdown.push("outbox", handle);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    pub(in crate::composition) struct NoProviderEffects;

    #[async_trait::async_trait]
    impl layer3_adapter::SandboxAdapter for NoProviderEffects {
        fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
            panic!("unexpected provider capability lookup")
        }

        async fn provision(
            &self,
            _: &layer3_adapter::SandboxSpec,
        ) -> layer3_adapter::Result<layer3_adapter::RuntimeHandle> {
            panic!("unexpected runtime provision")
        }

        async fn reconnect_agent(
            &self,
            _: &layer3_adapter::RuntimeHandle,
            _: u64,
            _: &layer3_adapter::AgentOpenRequest,
            _retained_settings: layer3_adapter::RetainedAgentSettings,
            _: &str,
            _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
        ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
            panic!("unexpected Agent reconnect")
        }

        async fn resources(
            &self,
            _: &layer3_adapter::RuntimeHandle,
        ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
            panic!("unexpected resource lookup")
        }

        async fn teardown(&self, _: &layer3_adapter::RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("unexpected runtime teardown")
        }
    }

    #[async_trait::async_trait]
    impl crate::outbox::home::HomeRetirementAuthority for NoProviderEffects {
        async fn fence_allocator(
            &self,
            _: &crate::store::outbox_debts::DebtCandidate,
            _: &crate::store::outbox_debts::HomeReleaseTarget,
            _: &str,
            _: &(dyn Fn() -> bool + Send + Sync),
        ) -> Result<(), crate::outbox::home::HomeReleaseFailure> {
            panic!("unexpected home fence")
        }

        async fn recover_migrated(
            &self,
            _: &crate::store::outbox_debts::DebtCandidate,
            _: &mongodb::bson::Document,
        ) -> Result<crate::outbox::home::RecoveredHome, crate::outbox::home::HomeReleaseFailure>
        {
            panic!("unexpected home recovery")
        }

        async fn checkpoint_cleanup(
            &self,
            _: &crate::store::outbox_debts::ClaimToken,
            _: &str,
            _: &layer3_adapter::agent_sandbox::NativePoolCleanup,
            _: &layer3_adapter::agent_sandbox::NativePoolCleanup,
        ) -> Result<
            layer3_adapter::agent_sandbox::NativePoolCleanup,
            crate::outbox::home::HomeReleaseFailure,
        > {
            panic!("unexpected home checkpoint")
        }
    }
}
