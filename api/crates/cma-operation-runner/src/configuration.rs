//! Agent Manager registration, local state and lifecycle drivers.

use std::{
    future::Future,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex as StdMutex, OnceLock,
    },
    time::Duration,
};
use tokio::{
    sync::{watch, Mutex},
    task::JoinHandle,
    time::Instant,
};

use crate::{
    agent_ownership::{
        receiver_containment::ContainedHandoffs, MaintenancePolicy, Member, PROTOCOL_VERSION,
    },
    containment::IntentTimes,
    drain_episode::DrainEpisode,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("configuration_spec.rs");

/// Process-local state used by the Agent Manager lifecycle drivers.
pub struct ManagerState<Lifecycle> {
    serving: AtomicBool,
    confirmed_ownership: StdMutex<Instant>,
    failed_by_expiry: AtomicBool,
    pub retired_cursor: AtomicUsize,
    pub unconfirmed_cursor: AtomicUsize,
    pub drain: Mutex<bool>,
    pub drain_episode: OnceLock<DrainEpisode>,
    pub contained: ContainedHandoffs,
    pub lifecycle: OnceLock<Lifecycle>,
    pub containment_times: StdMutex<IntentTimes>,
    pub supervisor: Mutex<Option<JoinHandle<Result<(), ()>>>>,
    pub supervisor_outcome: OnceLock<Result<(), String>>,
}

impl<Lifecycle> ManagerState<Lifecycle> {
    // formal: no decision — Store the supplied serving flag and confirmation time, with fresh unlatched state, zero cursors and empty locks and slots.
    pub fn new(serving: bool, confirmed_at: Instant) -> Self {
        Self {
            serving: AtomicBool::new(serving),
            confirmed_ownership: StdMutex::new(confirmed_at),
            failed_by_expiry: AtomicBool::new(false),
            retired_cursor: AtomicUsize::new(0),
            unconfirmed_cursor: AtomicUsize::new(0),
            drain: Mutex::new(false),
            drain_episode: OnceLock::new(),
            contained: ContainedHandoffs::default(),
            lifecycle: OnceLock::new(),
            containment_times: StdMutex::default(),
            supervisor: Mutex::new(None),
            supervisor_outcome: OnceLock::new(),
        }
    }

    // formal: core — Close local admission, then close coordinator admission and the registered lifecycle. | configuration::lifecycle_admission_shutdown
    pub fn stop_admission(
        &self,
        stop_coordinator: impl FnOnce(),
        close_lifecycle: impl FnOnce(&Lifecycle),
    ) {
        stop_manager_admission(
            || self.serving.store(false, Ordering::Release),
            stop_coordinator,
            || self.lifecycle.get(),
            close_lifecycle,
        );
    }

    // formal: core — Read coordinator readiness only when the local admission flag still serves. | configuration::manager_ready_action
    pub fn is_ready(&self, coordinator_ready: impl FnOnce() -> bool) -> bool {
        observe_manager_ready(self.serving.load(Ordering::Acquire), coordinator_ready)
    }

    // formal: no decision — Publish the serving flag after the activation driver completes registration.
    pub fn mark_serving(&self) {
        self.serving.store(true, Ordering::Release);
    }

    // formal: no decision — Publish the supplied confirmation sample under the retained lock.
    pub fn confirm_ownership(&self, started: Instant) {
        *self.confirmed_ownership.lock().unwrap() = started;
    }

    // formal: no decision — Sample the last confirmation under the retained lock.
    pub fn confirmation_sample(&self) -> Instant {
        *self.confirmed_ownership.lock().unwrap()
    }

    // formal: core — Require readiness before comparing the loss sample with the retained confirmation. | configuration::manager_confirmation_is_current
    pub fn confirmed_since(&self, loss: Instant, coordinator_ready: impl FnOnce() -> bool) -> bool {
        self.is_ready(coordinator_ready)
            && manager_confirmation_is_current(
                loss.saturating_duration_since(self.confirmation_sample())
                    .as_nanos(),
            )
    }

    // formal: no decision — Publish the supplied expiry failure observation.
    pub fn record_failure_expiry(&self, expired: bool) {
        self.failed_by_expiry.store(expired, Ordering::Release);
    }

    // formal: no decision — Read the retained expiry failure flag with its existing ordering.
    pub fn failed_by_expiry(&self) -> bool {
        self.failed_by_expiry.load(Ordering::Acquire)
    }
}

/// The registered maintenance policy and the follow-up on successful registration.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct ManagerRegistrationPlan {
    pub contains_failures: bool,
    pub enable_legacy_receiver_containment: bool,
}

/// Rule — Select the configured maintenance mode. Enable receiver-only containment only under legacy maintenance.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures manager_registration_plan_result(contains_failures, receiver_only, plan)))]
pub fn manager_registration_plan(
    contains_failures: bool,
    receiver_only: bool,
) -> ManagerRegistrationPlan {
    ManagerRegistrationPlan {
        contains_failures,
        enable_legacy_receiver_containment: receiver_only && !contains_failures,
    }
}

/// Rule — The registration uses the containment maintenance policy exactly when configured to contain failures.
#[cfg_attr(verus_keep_ghost, verus_spec(policy => ensures manager_maintenance_policy_result(plan, policy)))]
pub fn manager_maintenance_policy(plan: &ManagerRegistrationPlan) -> MaintenancePolicy {
    if plan.contains_failures {
        MaintenancePolicy::ContainFailures
    } else {
        MaintenancePolicy::Legacy
    }
}

// formal: core — Register with the checked maintenance policy and apply receiver-only containment to the registered manager after success. | configuration::manager_maintenance_policy
pub async fn register_configured_manager<Manager, Error, Registration>(
    contains_failures: bool,
    receiver_only: bool,
    register: impl FnOnce(MaintenancePolicy) -> Registration,
    enable_receiver_containment: impl FnOnce(&Manager),
) -> Result<Manager, Error>
where
    Registration: Future<Output = Result<Manager, Error>>,
{
    let plan = manager_registration_plan(contains_failures, receiver_only);
    let manager = register(manager_maintenance_policy(&plan)).await?;
    if plan.enable_legacy_receiver_containment {
        enable_receiver_containment(&manager);
    }
    Ok(manager)
}

// formal: core — Use the coordinator's observed policy to apply the checked legacy-only containment choice. | configuration::manager_registration_plan
pub fn enable_legacy_receiver_containment(contains_failures: bool, enable: impl FnOnce()) {
    if manager_registration_plan(contains_failures, true).enable_legacy_receiver_containment {
        enable();
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ManagerRegistrationDependency {
    OwnershipStore,
    InstanceIdentity,
}

/// Rule — Use the available registration input, or report the exact missing dependency.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manager_registration_input_result(value, dependency, result)))]
pub fn manager_registration_input<T>(
    value: Option<T>,
    dependency: ManagerRegistrationDependency,
) -> Result<T, &'static str> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("ownership store is missing");
        reveal_strlit("instance identity is missing");
    }
    match value {
        Some(value) => Ok(value),
        None => Err(match dependency {
            ManagerRegistrationDependency::OwnershipStore => "ownership store is missing",
            ManagerRegistrationDependency::InstanceIdentity => "instance identity is missing",
        }),
    }
}

/// Rule — Start the exact local member on the current protocol with no confirmed lease, no owned Agents and no drain.
#[cfg_attr(verus_keep_ghost, verus_spec(member => ensures initial_manager_member_result(instance_id, relay_address, capacity, member)))]
pub fn initial_manager_member(instance_id: String, relay_address: String, capacity: u32) -> Member {
    Member {
        instance_id,
        protocol: PROTOCOL_VERSION,
        relay_address,
        expires_at_ms: 0,
        draining: false,
        owned_agents: 0,
        max_owned_agents: capacity,
    }
}

/// Read the registration prerequisites in order and build the proposed member.
// formal: core — Read the ownership Store first and identity only after it is present. Use the checked inputs and construct the member without installing it. | configuration::manager_registration_input
pub fn prepare_manager_registration<'a, Store>(
    read_store: impl FnOnce() -> Option<Store>,
    read_identity: impl FnOnce() -> Option<&'a str>,
    relay_address: String,
    capacity: u32,
) -> Result<(Store, Member), &'static str> {
    let store =
        manager_registration_input(read_store(), ManagerRegistrationDependency::OwnershipStore)?;
    let instance = manager_registration_input(
        read_identity(),
        ManagerRegistrationDependency::InstanceIdentity,
    )?;
    Ok((
        store,
        initial_manager_member(instance.into(), relay_address, capacity),
    ))
}

/// Rule — Drain the exact registered lifecycle or report that the lifecycle is missing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manager_drain_lifecycle_result(registered, result)))]
pub fn manager_drain_lifecycle<Lifecycle>(
    registered: Option<Lifecycle>,
) -> Result<Lifecycle, &'static str> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("Agent Manager lifecycle drain is missing");
    }
    match registered {
        Some(lifecycle) => Ok(lifecycle),
        None => Err("Agent Manager lifecycle drain is missing"),
    }
}

// formal: core — Resolve the original lifecycle before sampling the clock and run it with the checked remaining budget. | configuration::manager_drain_lifecycle
pub async fn drain_manager_lifecycle<Lifecycle, Drain: Future<Output = Result<(), String>>>(
    registered: Option<Lifecycle>,
    until: Instant,
    sample: impl FnOnce() -> Instant,
    drain: impl FnOnce(Lifecycle, Duration) -> Drain,
) -> Result<(), String> {
    let lifecycle = manager_drain_lifecycle(registered)?;
    let remaining = until.saturating_duration_since(sample());
    let budget = crate::legacy_drain::lifecycle_drain_budget_ns(remaining.as_nanos());
    drain(lifecycle, Duration::from_nanos(budget)).await
}

/// Rule — Accept the initial lifecycle installation and report the exact duplicate error after a refused installation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_registration_result(installed, result)))]
pub fn lifecycle_registration_outcome<Lifecycle>(
    installed: Result<(), Lifecycle>,
) -> Result<(), &'static str> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("Agent Manager lifecycle already registered");
    }
    match installed {
        Ok(()) => Ok(()),
        Err(_) => Err("Agent Manager lifecycle already registered"),
    }
}

// formal: core — Attempt the existing OnceLock installation once and use its actual result. | configuration::lifecycle_registration_outcome
pub fn register_manager_lifecycle<Lifecycle>(
    slot: &OnceLock<Lifecycle>,
    lifecycle: Lifecycle,
) -> Result<(), &'static str> {
    lifecycle_registration_outcome(slot.set(lifecycle))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum LifecycleAdmissionShutdown<Lifecycle> {
    Close(Lifecycle),
    NoLifecycle,
}

/// Rule — Close the exact registered lifecycle when present. An absent lifecycle needs no close.
#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures lifecycle_admission_shutdown_result(lifecycle, action)))]
pub fn lifecycle_admission_shutdown<Lifecycle>(
    lifecycle: Option<Lifecycle>,
) -> LifecycleAdmissionShutdown<Lifecycle> {
    match lifecycle {
        Some(lifecycle) => LifecycleAdmissionShutdown::Close(lifecycle),
        None => LifecycleAdmissionShutdown::NoLifecycle,
    }
}

// formal: core — Close local admission, then coordinator admission, and only then look up and close the registered lifecycle. | configuration::lifecycle_admission_shutdown
pub fn stop_manager_admission<Lifecycle>(
    stop_serving: impl FnOnce(),
    stop_coordinator: impl FnOnce(),
    lifecycle: impl FnOnce() -> Option<Lifecycle>,
    close_lifecycle: impl FnOnce(Lifecycle),
) {
    stop_serving();
    stop_coordinator();
    if let LifecycleAdmissionShutdown::Close(registered) = lifecycle_admission_shutdown(lifecycle())
    {
        close_lifecycle(registered);
    }
}

/// Observations made in order when a caller asks if the manager is ready.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ManagerReadyObservation {
    Serving(bool),
    Coordinator(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ManagerReadyAction {
    ReadCoordinator,
    Ready,
    NotReady,
}

/// Rule — A serving manager needs a ready coordinator. A stopped manager needs no coordinator read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manager_ready_result(observed, result)))]
pub fn manager_ready_action(observed: ManagerReadyObservation) -> ManagerReadyAction {
    match observed {
        ManagerReadyObservation::Serving(true) => ManagerReadyAction::ReadCoordinator,
        ManagerReadyObservation::Coordinator(true) => ManagerReadyAction::Ready,
        ManagerReadyObservation::Serving(false) | ManagerReadyObservation::Coordinator(false) => {
            ManagerReadyAction::NotReady
        }
    }
}

// formal: core — Only a serving manager reads coordinator readiness. | configuration::manager_ready_action
pub fn observe_manager_ready(serving: bool, coordinator_ready: impl FnOnce() -> bool) -> bool {
    match manager_ready_action(ManagerReadyObservation::Serving(serving)) {
        ManagerReadyAction::ReadCoordinator => {
            manager_ready_action(ManagerReadyObservation::Coordinator(coordinator_ready()))
                == ManagerReadyAction::Ready
        }
        ManagerReadyAction::Ready | ManagerReadyAction::NotReady => false,
    }
}

/// Rule — Confirmation is current when the loss sample is no later than the confirmation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manager_confirmation_result(after_confirmation_ns, result)))]
pub fn manager_confirmation_is_current(after_confirmation_ns: u128) -> bool {
    after_confirmation_ns == 0
}

/// Inputs to the failure poll in observation order.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ManagerFailureObservation {
    Ready(bool),
    Draining(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ManagerFailureAction {
    ReadDraining,
    Wait,
    Fail,
}

/// Rule — Read drain status only after failed readiness. Only a non-draining failure stops the manager.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manager_failure_result(observed, result)))]
pub fn manager_failure_action(observed: ManagerFailureObservation) -> ManagerFailureAction {
    match observed {
        ManagerFailureObservation::Ready(false) => ManagerFailureAction::ReadDraining,
        ManagerFailureObservation::Ready(true) | ManagerFailureObservation::Draining(true) => {
            ManagerFailureAction::Wait
        }
        ManagerFailureObservation::Draining(false) => ManagerFailureAction::Fail,
    }
}

// formal: core — Read draining only for an unavailable coordinator, then use the checked failure action. | configuration::manager_failure_action
pub fn observe_manager_failure(coordinator_ready: bool, draining: impl FnOnce() -> bool) -> bool {
    let action = match manager_failure_action(ManagerFailureObservation::Ready(coordinator_ready)) {
        ManagerFailureAction::ReadDraining => {
            manager_failure_action(ManagerFailureObservation::Draining(draining()))
        }
        action => action,
    };
    action == ManagerFailureAction::Fail
}

// formal: core — Apply the readiness and drain rule before awaiting the failure write or waiting on the same watch and one-second retry. | configuration::manager_failure_action
pub async fn wait_for_manager_failure<Fail: Future<Output = ()>>(
    mut failure: watch::Receiver<bool>,
    mut coordinator_ready: impl FnMut() -> bool,
    mut draining: impl FnMut() -> bool,
    fail: impl FnOnce() -> Fail,
) {
    loop {
        if observe_manager_failure(coordinator_ready(), &mut draining) {
            fail().await;
            return;
        }
        tokio::select! {
            _ = failure.wait_for(|failed| *failed) => return,
            _ = tokio::time::sleep(Duration::from_secs(1)) => (),
        }
    }
}

/// The last completed observation of Agent Manager activation.
#[derive(Clone, Copy)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ManagerActivationObservation {
    Lifecycle(bool),
    Registration(bool),
    Ready(bool),
    SupervisorPresent(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ManagerActivationAction {
    MissingLifecycle,
    Register,
    RegistrationFailed,
    ReadReady,
    MembershipExpired,
    ReadSupervisor,
    SpawnAndPublish,
    Publish,
}

/// Rule — Register only with a lifecycle, stop at a failed or expired registration, and start a supervisor only if absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manager_activation_result(observed, result)))]
pub fn manager_activation_action(
    observed: ManagerActivationObservation,
) -> ManagerActivationAction {
    match observed {
        ManagerActivationObservation::Lifecycle(false) => ManagerActivationAction::MissingLifecycle,
        ManagerActivationObservation::Lifecycle(true) => ManagerActivationAction::Register,
        ManagerActivationObservation::Registration(false) => {
            ManagerActivationAction::RegistrationFailed
        }
        ManagerActivationObservation::Registration(true) => ManagerActivationAction::ReadReady,
        ManagerActivationObservation::Ready(false) => ManagerActivationAction::MembershipExpired,
        ManagerActivationObservation::Ready(true) => ManagerActivationAction::ReadSupervisor,
        ManagerActivationObservation::SupervisorPresent(false) => {
            ManagerActivationAction::SpawnAndPublish
        }
        ManagerActivationObservation::SupervisorPresent(true) => ManagerActivationAction::Publish,
    }
}

pub trait ManagerActivationPort: Sync {
    type Supervisor: Send;

    fn lifecycle_registered(&self) -> bool;
    fn supervisor(&self) -> &Mutex<Option<Self::Supervisor>>;
    fn sample_activation_clock(&self) -> Instant;
    fn register_membership(&self) -> impl Future<Output = bool> + Send;
    fn coordinator_ready(&self) -> bool;
    fn spawn_supervisor(&self) -> Self::Supervisor;
    fn confirm_ownership(&self, started: Instant);
    fn mark_serving(&self);
}

// formal: core — Under the existing supervisor lock, carry out the checked registration, readiness, spawn and publication actions. | configuration::manager_activation_action
pub async fn activate_manager(port: &impl ManagerActivationPort) -> Result<(), &'static str> {
    use ManagerActivationAction as Action;
    use ManagerActivationObservation as Observation;

    if manager_activation_action(Observation::Lifecycle(port.lifecycle_registered()))
        == Action::MissingLifecycle
    {
        return Err("Agent Manager lifecycle drain is missing");
    }
    let mut supervisor = port.supervisor().lock().await;
    let started = port.sample_activation_clock();
    if manager_activation_action(Observation::Registration(port.register_membership().await))
        == Action::RegistrationFailed
    {
        return Err("Agent Manager membership registration failed");
    }
    if manager_activation_action(Observation::Ready(port.coordinator_ready()))
        == Action::MembershipExpired
    {
        return Err("Agent Manager membership expired during startup");
    }
    if manager_activation_action(Observation::SupervisorPresent(supervisor.is_some()))
        == Action::SpawnAndPublish
    {
        *supervisor = Some(port.spawn_supervisor());
    }
    port.confirm_ownership(started);
    port.mark_serving();
    Ok(())
}
