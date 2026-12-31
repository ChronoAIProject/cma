//! Maintenance policy selected when registering the Agent Manager.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("configuration_spec.rs");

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
