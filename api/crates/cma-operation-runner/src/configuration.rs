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
