//! Assembled control-plane services and worker handles.
use super::*;
use axum::Router;
mod openapi;

pub(crate) enum StartupComposition {
    Execution(Box<ControlPlaneComposition>),
    ReleaseQuarantined(Router),
}

impl StartupComposition {
    pub(crate) async fn build(
        config: &Config,
        #[cfg(feature = "qualification-hooks")] qualification: Option<cma_qualification::Registry>,
    ) -> Result<Self, String> {
        openapi::warm(layer1_public::rest::openapi_cache::warm).await?;
        // Mint the boot incarnation once so registration and worker leases identify the same process.
        let instance_id = uuid::Uuid::new_v4().to_string();
        let stores = stores::connect(config, &instance_id).await?;
        if stores
            .runtime_pointer
            .as_ref()
            .is_some_and(|source| source.is_quarantined())
        {
            return runtime_quarantine::compose(config, stores)
                .await
                .map(Self::ReleaseQuarantined);
        }
        Ok(Self::Execution(Box::new(
            ControlPlaneComposition::assemble(
                config,
                stores,
                instance_id,
                #[cfg(feature = "qualification-hooks")]
                qualification,
            )
            .await?,
        )))
    }
}

pub(crate) struct ControlPlaneComposition {
    pub creation_outcomes: Option<Arc<crate::store::creation_outcomes::CreationOutcomes>>,
    pub document_reclaimer: Option<crate::document_artifacts::ReclamationWorker>,
    pub router: Router,
    pub agent_manager: Option<Arc<crate::agent_manager::AgentManager>>,
    pub agent_relay: Option<Arc<crate::agent_manager::relay::Relay>>,
    pub shard_router: Arc<crate::agent_manager::shard_router::ShardRouter>,
    pub(super) shard_membership: Option<agent_manager::ShardMembership>,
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
    pub native_warm_pools: Arc<crate::warm_pools::NativeWarmPools>,
    pub runtime_pointer: Option<Arc<crate::runtime_pointer::RuntimePointerController>>,
    pub native_prepared: crate::sandbox::native_prepared::NativePreparedWorker,
    pub agent_access_worker: crate::agent_access_worker::AgentAccessWorker,
}

impl ControlPlaneComposition {
    pub(crate) fn start_lifecycle_generation(
        &mut self,
        shutdown: &mut crate::shutdown::ShutdownCoordinator,
    ) {
        if let Some(membership) = self.shard_membership.take() {
            membership.register(shutdown);
        }
    }

    /// Give the outbox the same stop signal and joined shutdown as the other execution workers.
    #[allow(dead_code)] // E1 calls this when D4's concrete worker is available.
    pub(crate) fn register_outbox_worker(
        shutdown: &mut crate::shutdown::ShutdownCoordinator,
        spawn: impl FnOnce(tokio::sync::watch::Receiver<bool>) -> tokio::task::JoinHandle<()>,
    ) {
        let handle = spawn(shutdown.subscribe());
        shutdown.push("outbox", handle);
    }
}

#[cfg(test)]
mod tests {
    use super::ControlPlaneComposition;
    use crate::shutdown::{signalled, ShutdownCoordinator};
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn outbox_registration_joins_worker_after_shutdown() {
        let mut shutdown = ShutdownCoordinator::new();
        let (stopped, mut completion) = oneshot::channel();
        let mut starts = 0;

        ControlPlaneComposition::register_outbox_worker(&mut shutdown, |signal| {
            starts += 1;
            tokio::spawn(async move {
                signalled(signal).await;
                stopped.send(()).expect("shutdown observer is alive");
            })
        });

        assert_eq!(starts, 1);
        assert_eq!(
            completion.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        );
        assert_eq!(shutdown.drain().await, 0);
        assert_eq!(completion.try_recv(), Ok(()));
    }
}
