//! One participating process: renew, rebalance, revoke receivers, then release.
#[path = "agent_manager/containment_port.rs"]
mod containment;
#[cfg(all(test, unix))]
mod drain {
    #[tokio::test]
    #[ignore = "helper invoked only by sigterm_publishes_draining_before_handoff_and_exits_within_25s"]
    async fn drain_sigterm_child() {
        super::drain_contained_mongo_tests::run_sigterm_child().await;
    }
}
#[path = "agent_manager/drain_port.rs"]
mod drain_contained;
#[cfg(test)]
mod drain_contained_mongo_tests;
#[cfg(test)]
pub(crate) use cma_operation_runner::legacy_drain::handoff as drain_receiver_for_test;
pub(crate) use cma_operation_runner::receiver::DrainCause;
#[path = "agent_manager/maintenance_port.rs"]
mod maintenance;
pub(crate) mod relay;
#[path = "agent_manager/renewal_port.rs"]
mod renewal;
pub(crate) mod shard_router;
pub(crate) mod takeover;
use crate::{
    config::{AgentManagerReplicas, FeatureFlags},
    sandbox::LiveAgentRegistry,
    store::MongoSandboxStore,
};
use cma_operation_runner::configuration::{
    activate_manager, drain_manager_lifecycle, enable_legacy_receiver_containment,
    manager_confirmation_is_current, observe_manager_ready, prepare_manager_registration,
    register_configured_manager, register_manager_lifecycle, stop_manager_admission,
    wait_for_manager_failure, ManagerActivationPort, ManagerState,
};
use cma_operation_runner::drain_episode::DRAIN_EPISODE_CAP_NS;
use cma_operation_runner::legacy_drain::drain_legacy;
#[cfg(test)]
use layer2_core::agent_ownership::{Member, PROTOCOL_VERSION};
#[cfg(test)]
use layer2_core::AgentId;
use layer2_core::{
    agent_ownership::{MaintenancePolicy, OwnershipCoordinator},
    sandbox::store::AgentStore,
};
#[cfg(test)]
use std::collections::BTreeMap;
#[cfg(test)]
use std::sync::{atomic::AtomicBool, Mutex, OnceLock};
use std::{
    sync::{atomic::Ordering, Arc},
    time::Duration,
};
use tokio::time::Instant;

pub(crate) struct AgentManager {
    pub coordinator: Arc<OwnershipCoordinator>,
    ownership: Option<Arc<crate::store::agent_ownership::MongoAgentOwnership>>,
    mongo_store: Option<Arc<MongoSandboxStore>>,
    store: Arc<dyn AgentStore>,
    registry: Arc<LiveAgentRegistry>,
    state: ManagerState<crate::agent_lifecycle::LifecycleDrain>,
}

impl AgentManager {
    // formal: core — Supply the existing serving, coordinator and lifecycle effects to the ordered Runner shutdown. | configuration::stop_manager_admission
    pub(crate) fn stop_admission(&self) {
        stop_manager_admission(
            || self.state.serving.store(false, Ordering::Release),
            || self.coordinator.stop_admission(),
            || self.state.lifecycle.get(),
            |lifecycle| lifecycle.close(),
        );
    }

    // formal: blocked — Sample the caller's drain deadline and pass the PreStop cause. | sigterm_publishes_draining_before_handoff_and_exits_within_25s
    pub async fn drain(&self) -> Result<(), String> {
        self.drain_contained(
            DrainCause::PreStop,
            Instant::now() + Duration::from_nanos(DRAIN_EPISODE_CAP_NS),
        )
        .await
    }

    // formal: core — Provide the original lifecycle and registry effects to the ordered Runner drain. | legacy_drain::drain_legacy
    async fn drain_inner(&self, until: Instant) -> Result<(), String> {
        drain_legacy(
            &self.state.drain,
            &self.coordinator,
            until,
            |until| async move {
                drain_manager_lifecycle(
                    self.state.lifecycle.get(),
                    until,
                    Instant::now,
                    |lifecycle, budget| async move {
                        lifecycle
                            .drain(budget)
                            .await
                            .map_err(|error| error.to_string())
                    },
                )
                .await
            },
            |token| self.registry.detach_owner(token),
        )
        .await
    }

    // formal: core — Register the Store and registry using the checked plan and apply receiver-only containment after success. | configuration::register_configured_manager
    pub(crate) async fn register_configured(
        store: Arc<MongoSandboxStore>,
        registry: Arc<LiveAgentRegistry>,
        settings: &AgentManagerReplicas,
        features: &FeatureFlags,
    ) -> Result<Arc<Self>, String> {
        register_configured_manager(
            features.am_failure_containment_enabled,
            features.receiver_housekeeping_containment,
            move |policy| async move {
                Self::register_with_policy_options(
                    store,
                    registry,
                    settings.relay_address.clone(),
                    settings.max_owned_agents,
                    features.ownership_cleanup_pacing,
                    policy,
                    true,
                )
                .await
            },
            |manager| manager.enable_receiver_containment(),
        )
        .await
    }

    #[cfg(test)]
    pub async fn register(
        store: Arc<MongoSandboxStore>,
        registry: Arc<LiveAgentRegistry>,
        address: String,
        capacity: u32,
        cleanup_pacing: bool,
        batch_renewal: bool,
    ) -> Result<Arc<Self>, String> {
        Self::register_with_policy_options(
            store,
            registry,
            address,
            capacity,
            cleanup_pacing,
            MaintenancePolicy::Legacy,
            batch_renewal,
        )
        .await
    }

    #[cfg(test)]
    pub async fn register_with_policy(
        store: Arc<MongoSandboxStore>,
        registry: Arc<LiveAgentRegistry>,
        address: String,
        capacity: u32,
        cleanup_pacing: bool,
        policy: MaintenancePolicy,
    ) -> Result<Arc<Self>, String> {
        Self::register_with_policy_options(
            store,
            registry,
            address,
            capacity,
            cleanup_pacing,
            policy,
            false,
        )
        .await
    }

    // formal: core — Use the checked Store and identity prerequisites before installing the new member and registry. | configuration::prepare_manager_registration
    pub async fn register_with_policy_options(
        store: Arc<MongoSandboxStore>,
        registry: Arc<LiveAgentRegistry>,
        address: String,
        capacity: u32,
        cleanup_pacing: bool,
        policy: MaintenancePolicy,
        batch_renewal: bool,
    ) -> Result<Arc<Self>, String> {
        let (ownership, member) = prepare_manager_registration(
            || store.agent_ownership.clone(),
            || store.agent_manager_instance(),
            address,
            capacity,
        )?;
        let coordinator = OwnershipCoordinator::prepare_with_policy_options(
            ownership.clone(),
            member,
            cleanup_pacing,
            policy,
            batch_renewal,
        );
        registry.install_ownership(coordinator.clone());
        coordinator.install_pause_lookup(store.clone());
        let manager = Arc::new(Self {
            coordinator,
            ownership: Some(ownership),
            mongo_store: Some(store.clone()),
            store,
            registry,
            state: ManagerState::new(false, Instant::now()),
        });
        Ok(manager)
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        coordinator: Arc<OwnershipCoordinator>,
        store: Arc<dyn AgentStore>,
        registry: Arc<LiveAgentRegistry>,
    ) -> Arc<Self> {
        registry.install_ownership(coordinator.clone());
        Arc::new(Self {
            state: ManagerState::new(coordinator.is_ready(), Instant::now()),
            coordinator,
            ownership: None,
            mongo_store: None,
            store,
            registry,
        })
    }

    /// Extend legacy receiver containment to transient lease release failures.
    // formal: core — Apply the legacy-only effect using the coordinator's current maintenance policy. | configuration::enable_legacy_receiver_containment
    pub fn enable_receiver_containment(&self) {
        enable_legacy_receiver_containment(self.coordinator.contains_failures(), || {
            self.state.contained.enable();
        });
    }

    // formal: core — Install the lifecycle into the original slot and preserve the checked duplicate error. | configuration::register_manager_lifecycle
    pub fn register_lifecycle(
        &self,
        lifecycle: crate::agent_lifecycle::LifecycleDrain,
    ) -> Result<(), String> {
        register_manager_lifecycle(&self.state.lifecycle, lifecycle).map_err(str::to_owned)
    }

    // formal: core — Run the checked activation on this manager's registered lifecycle and supervisor slot. | configuration::activate_manager
    pub async fn activate(self: &Arc<Self>) -> Result<(), String> {
        activate_manager(&ManagerActivation(self))
            .await
            .map_err(str::to_owned)
    }

    // formal: core — Read the coordinator only while the local admission gate serves. | configuration::observe_manager_ready
    pub fn is_ready(&self) -> bool {
        observe_manager_ready(self.state.serving.load(Ordering::Acquire), || {
            self.coordinator.is_ready()
        })
    }

    // formal: no decision — Publish the supplied confirmation sample under the retained lock.
    fn confirm_ownership(&self, started: Instant) {
        *self.state.confirmed_ownership.lock().unwrap() = started;
    }

    // formal: core — When ready, compare the loss sample with the admission confirmation under the existing lock. | configuration::manager_confirmation_is_current
    pub(crate) fn confirmed_since(&self, loss: Instant) -> bool {
        self.is_ready()
            && manager_confirmation_is_current(
                loss.saturating_duration_since(*self.state.confirmed_ownership.lock().unwrap())
                    .as_nanos(),
            )
    }

    // formal: no decision — Read the retained expiry failure flag with its existing ordering.
    pub(crate) fn failed_by_expiry(&self) -> bool {
        self.state.failed_by_expiry.load(Ordering::Acquire)
    }

    // formal: core — Acquire the original coordinator watch before the ordered failure poll. | configuration::wait_for_manager_failure
    pub async fn failed(&self) {
        wait_for_manager_failure(
            self.coordinator.failure_signal(),
            || self.coordinator.is_ready(),
            || self.coordinator.is_draining(),
            || self.coordinator.fail(),
        )
        .await;
    }
}

struct ManagerActivation<'a>(&'a Arc<AgentManager>);

impl ManagerActivationPort for ManagerActivation<'_> {
    type Supervisor = tokio::task::JoinHandle<Result<(), ()>>;

    // formal: no decision — Observe the original lifecycle slot.
    fn lifecycle_registered(&self) -> bool {
        self.0.state.lifecycle.get().is_some()
    }

    // formal: no decision — Borrow the existing supervisor lock.
    fn supervisor(&self) -> &tokio::sync::Mutex<Option<Self::Supervisor>> {
        &self.0.state.supervisor
    }

    // formal: no decision — Read the monotonic clock once.
    fn sample_activation_clock(&self) -> Instant {
        Instant::now()
    }

    // formal: no decision — Observe whether the original membership activation succeeded.
    async fn register_membership(&self) -> bool {
        self.0.coordinator.activate().await.is_ok()
    }

    // formal: no decision — Read the coordinator readiness at the original point.
    fn coordinator_ready(&self) -> bool {
        self.0.coordinator.is_ready()
    }

    // formal: no decision — Start the original renewal supervisor.
    fn spawn_supervisor(&self) -> Self::Supervisor {
        renewal::spawn(self.0)
    }

    // formal: no decision — Publish the exact activation sample through the original lock.
    fn confirm_ownership(&self, started: Instant) {
        self.0.confirm_ownership(started);
    }

    // formal: no decision — Release the original serving flag.
    fn mark_serving(&self) {
        self.0.state.serving.store(true, Ordering::Release);
    }
}
