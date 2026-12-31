//! One participating process: renew, rebalance, revoke receivers, then release.
mod containment;
mod drain;
mod drain_contained;
#[cfg(test)]
mod drain_contained_mongo_tests;
#[cfg(test)]
pub(crate) use drain::handoff as drain_receiver_for_test;
pub(crate) use cma_operation_runner::receiver::DrainCause;
#[path = "agent_manager/maintenance_port.rs"]
mod maintenance;
pub(crate) mod relay;
mod renewal;
pub(crate) mod shard_router;
pub(crate) mod takeover;
use crate::{
    config::{AgentManagerReplicas, FeatureFlags},
    sandbox::LiveAgentRegistry,
    store::MongoSandboxStore,
};
use cma_operation_runner::agent_ownership::receiver_containment::ContainedHandoffs;
use cma_operation_runner::configuration::manager_registration_plan;
use cma_operation_runner::drain_episode::DrainEpisode;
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
    containment_times: Mutex<containment::IntentTimes>,
    supervisor: tokio::sync::Mutex<Option<tokio::task::JoinHandle<Result<(), ()>>>>,
    supervisor_outcome: OnceLock<Result<(), String>>,
}

impl AgentManager {
    // formal: blocked — Register the Store and registry using the selected plan, then enable legacy receiver containment after success only. | configuration::manager_registration_preserves_both_containment_flags
    pub(crate) async fn register_configured(
        store: Arc<MongoSandboxStore>,
        registry: Arc<LiveAgentRegistry>,
        settings: &AgentManagerReplicas,
        features: &FeatureFlags,
    ) -> Result<Arc<Self>, String> {
        let plan = manager_registration_plan(
            features.am_failure_containment_enabled,
            features.receiver_housekeeping_containment,
        );
        let policy = if plan.contains_failures {
            MaintenancePolicy::ContainFailures
        } else {
            MaintenancePolicy::Legacy
        };
        let manager = Self::register_with_policy_options(
            store,
            registry,
            settings.relay_address.clone(),
            settings.max_owned_agents,
            features.ownership_cleanup_pacing,
            policy,
            true,
        )
        .await?;
        if plan.enable_legacy_receiver_containment {
            manager.enable_receiver_containment();
        }
        Ok(manager)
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
    pub fn enable_receiver_containment(&self) {
        if !self.coordinator.contains_failures() {
            self.contained.enable();
        }
    }

    pub fn register_lifecycle(
        &self,
        lifecycle: crate::agent_lifecycle::LifecycleDrain,
    ) -> Result<(), String> {
        self.lifecycle
            .set(lifecycle)
            .map_err(|_| "Agent Manager lifecycle already registered".into())
    }

    pub async fn activate(self: &Arc<Self>) -> Result<(), String> {
        if self.lifecycle.get().is_none() {
            return Err("Agent Manager lifecycle drain is missing".into());
        }
        let mut supervisor = self.supervisor.lock().await;
        let confirmation_started = Instant::now();
        self.coordinator
            .activate()
            .await
            .map_err(|_| "Agent Manager membership registration failed")?;
        if !self.coordinator.is_ready() {
            return Err("Agent Manager membership expired during startup".into());
        }
        if supervisor.is_none() {
            *supervisor = Some(renewal::spawn(self));
        }
        self.confirm_ownership(confirmation_started);
        self.serving.store(true, Ordering::Release);
        Ok(())
    }

    pub fn is_ready(&self) -> bool {
        self.serving.load(Ordering::Acquire) && self.coordinator.is_ready()
    }

    fn confirm_ownership(&self, started: Instant) {
        *self.confirmed_ownership.lock().unwrap() = started;
    }

    pub(crate) fn confirmed_since(&self, loss: Instant) -> bool {
        self.is_ready() && *self.confirmed_ownership.lock().unwrap() >= loss
    }

    pub(crate) fn failed_by_expiry(&self) -> bool {
        self.failed_by_expiry.load(Ordering::Acquire)
    }

    pub async fn failed(&self) {
        let mut failure = self.coordinator.failure_signal();
        loop {
            if !self.coordinator.is_ready() && !self.coordinator.is_draining() {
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
