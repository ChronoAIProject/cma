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
pub(crate) mod shard_router {
    pub(crate) use cma_operation_runner::shard_router::{
        preferred_member, DispatchRouting, ShardRouter, ShardView,
    };
    #[cfg(test)]
    mod tests;
    #[cfg(test)]
    pub(crate) use tests::DispatchFixture;
}
pub(crate) mod takeover;
use crate::{
    config::{AgentManagerReplicas, FeatureFlags},
    sandbox::LiveAgentRegistry,
    store::MongoSandboxStore,
};
use cma_operation_runner::agent_ownership::receiver_containment::ContainedHandoffs;
use cma_operation_runner::configuration::{
    activate_manager, enable_legacy_receiver_containment, manager_confirmation_is_current,
    observe_manager_failure, observe_manager_ready, register_configured_manager,
    stop_manager_admission, ManagerActivationPort,
};
use cma_operation_runner::containment::IntentTimes;
use cma_operation_runner::drain_episode::{DrainEpisode, DRAIN_EPISODE_CAP_NS};
use cma_operation_runner::legacy_drain::{drain_legacy, lifecycle_drain_budget_ns};
#[cfg(test)]
use layer2_core::AgentId;
use layer2_core::{
    agent_ownership::{MaintenancePolicy, Member, OwnershipCoordinator, PROTOCOL_VERSION},
    sandbox::store::AgentStore,
};
#[cfg(test)]
use std::collections::BTreeMap;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};
use tokio::time::Instant;

pub(crate) struct AgentManager {
    pub coordinator: Arc<OwnershipCoordinator>,
    ownership: Option<Arc<crate::store::agent_ownership::MongoAgentOwnership>>,
    mongo_store: Option<Arc<MongoSandboxStore>>,
    store: Arc<dyn AgentStore>,
    registry: Arc<LiveAgentRegistry>,
    serving: AtomicBool,
    confirmed_ownership: Mutex<Instant>,
    failed_by_expiry: AtomicBool,
    retired_cursor: std::sync::atomic::AtomicUsize,
    unconfirmed_cursor: std::sync::atomic::AtomicUsize,
    drain: tokio::sync::Mutex<bool>,
    drain_episode: OnceLock<DrainEpisode>,
    contained: ContainedHandoffs,
    lifecycle: OnceLock<crate::agent_lifecycle::LifecycleDrain>,
    containment_times: Mutex<IntentTimes>,
    supervisor: tokio::sync::Mutex<Option<tokio::task::JoinHandle<Result<(), ()>>>>,
    supervisor_outcome: OnceLock<Result<(), String>>,
}

impl AgentManager {
    // formal: core — Supply the existing serving, coordinator and lifecycle effects to the ordered Runner shutdown. | configuration::stop_manager_admission
    pub(crate) fn stop_admission(&self) {
        stop_manager_admission(
            || self.serving.store(false, Ordering::Release),
            || self.coordinator.stop_admission(),
            || self.lifecycle.get(),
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

    // formal: blocked — Provide the application lifecycle and registry effects to the ordered Runner drain. | sigterm_publishes_draining_before_handoff_and_exits_within_25s
    async fn drain_inner(&self, until: Instant) -> Result<(), String> {
        drain_legacy(
            &self.drain,
            &self.coordinator,
            until,
            |until| async move {
                let lifecycle = self
                    .lifecycle
                    .get()
                    .ok_or("Agent Manager lifecycle drain is missing")?;
                let remaining = until.saturating_duration_since(Instant::now());
                lifecycle
                    .drain(Duration::from_nanos(lifecycle_drain_budget_ns(
                        remaining.as_nanos(),
                    )))
                    .await
                    .map_err(|error| error.to_string())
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

    pub async fn register_with_policy_options(
        store: Arc<MongoSandboxStore>,
        registry: Arc<LiveAgentRegistry>,
        address: String,
        capacity: u32,
        cleanup_pacing: bool,
        policy: MaintenancePolicy,
        batch_renewal: bool,
    ) -> Result<Arc<Self>, String> {
        let ownership = store
            .agent_ownership
            .clone()
            .ok_or("ownership store is missing")?;
        let coordinator = OwnershipCoordinator::prepare_with_policy_options(
            ownership.clone(),
            Member {
                instance_id: store
                    .agent_manager_instance()
                    .ok_or("instance identity is missing")?
                    .into(),
                protocol: PROTOCOL_VERSION,
                relay_address: address,
                expires_at_ms: 0,
                draining: false,
                owned_agents: 0,
                max_owned_agents: capacity,
            },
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
            serving: AtomicBool::new(false),
            confirmed_ownership: Mutex::new(Instant::now()),
            failed_by_expiry: AtomicBool::new(false),
            retired_cursor: std::sync::atomic::AtomicUsize::new(0),
            unconfirmed_cursor: std::sync::atomic::AtomicUsize::new(0),
            drain: tokio::sync::Mutex::new(false),
            drain_episode: OnceLock::new(),
            contained: Default::default(),
            lifecycle: OnceLock::new(),
            containment_times: Mutex::default(),
            supervisor: tokio::sync::Mutex::new(None),
            supervisor_outcome: OnceLock::new(),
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
            serving: AtomicBool::new(coordinator.is_ready()),
            confirmed_ownership: Mutex::new(Instant::now()),
            failed_by_expiry: AtomicBool::new(false),
            coordinator,
            ownership: None,
            mongo_store: None,
            store,
            registry,
            retired_cursor: std::sync::atomic::AtomicUsize::new(0),
            unconfirmed_cursor: std::sync::atomic::AtomicUsize::new(0),
            drain: tokio::sync::Mutex::new(false),
            drain_episode: OnceLock::new(),
            contained: Default::default(),
            lifecycle: OnceLock::new(),
            containment_times: Mutex::default(),
            supervisor: tokio::sync::Mutex::new(None),
            supervisor_outcome: OnceLock::new(),
        })
    }

    /// Extend legacy receiver containment to transient lease release failures.
    // formal: core — Apply the legacy-only effect using the coordinator's current maintenance policy. | configuration::enable_legacy_receiver_containment
    pub fn enable_receiver_containment(&self) {
        enable_legacy_receiver_containment(self.coordinator.contains_failures(), || {
            self.contained.enable();
        });
    }

    pub fn register_lifecycle(
        &self,
        lifecycle: crate::agent_lifecycle::LifecycleDrain,
    ) -> Result<(), String> {
        self.lifecycle
            .set(lifecycle)
            .map_err(|_| "Agent Manager lifecycle already registered".into())
    }

    // formal: core — Run the checked activation on this manager's registered lifecycle and supervisor slot. | configuration::activate_manager
    pub async fn activate(self: &Arc<Self>) -> Result<(), String> {
        activate_manager(&ManagerActivation(self))
            .await
            .map_err(str::to_owned)
    }

    // formal: core — Read the coordinator only while the local admission gate serves. | configuration::observe_manager_ready
    pub fn is_ready(&self) -> bool {
        observe_manager_ready(self.serving.load(Ordering::Acquire), || {
            self.coordinator.is_ready()
        })
    }

    fn confirm_ownership(&self, started: Instant) {
        *self.confirmed_ownership.lock().unwrap() = started;
    }

    // formal: core — When ready, compare the loss sample with the admission confirmation under the existing lock. | configuration::manager_confirmation_is_current
    pub(crate) fn confirmed_since(&self, loss: Instant) -> bool {
        self.is_ready()
            && manager_confirmation_is_current(
                loss.saturating_duration_since(*self.confirmed_ownership.lock().unwrap())
                    .as_nanos(),
            )
    }

    pub(crate) fn failed_by_expiry(&self) -> bool {
        self.failed_by_expiry.load(Ordering::Acquire)
    }

    // formal: core — Poll failure with drain status read only after the coordinator is unready. | configuration::observe_manager_failure
    pub async fn failed(&self) {
        let mut failure = self.coordinator.failure_signal();
        loop {
            if observe_manager_failure(self.coordinator.is_ready(), || {
                self.coordinator.is_draining()
            }) {
                self.coordinator.fail().await;
                return;
            }
            tokio::select! {
                _ = failure.wait_for(|failed| *failed) => return,
                _ = tokio::time::sleep(Duration::from_secs(1)) => (),
            }
        }
    }
}

struct ManagerActivation<'a>(&'a Arc<AgentManager>);

impl ManagerActivationPort for ManagerActivation<'_> {
    type Supervisor = tokio::task::JoinHandle<Result<(), ()>>;

    // formal: no decision — Observe the original lifecycle slot.
    fn lifecycle_registered(&self) -> bool {
        self.0.lifecycle.get().is_some()
    }

    // formal: no decision — Borrow the existing supervisor lock.
    fn supervisor(&self) -> &tokio::sync::Mutex<Option<Self::Supervisor>> {
        &self.0.supervisor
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
        self.0.serving.store(true, Ordering::Release);
    }
}
