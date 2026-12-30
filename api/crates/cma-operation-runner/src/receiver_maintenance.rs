//! Decisions for receiver maintenance.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("receiver_maintenance_spec.rs");

/// One action performed by the receiver maintenance caller.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverMaintenanceStep {
    ServiceRetirements,
    PollAcquisitions,
    RetireInactive,
    RetryContained,
    ClearCompletedTimings,
    RecoverUnconfirmed,
    MaintainHandoffs,
}

/// The policy selects a single service pass or a sequence of legacy actions.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiverMaintenancePlan {
    Contained(ReceiverMaintenanceStep),
    Legacy([ReceiverMaintenanceStep; 6]),
}

// Rule — Containment mode services retirements alone. The legacy pass orders acquisition polling, inactive retirement, contained retry, cleanup of completed timing entries, recovery of unconfirmed retirements, then handoffs.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receiver_maintenance_plan_result(contains_failures, result)))]
pub fn receiver_maintenance_plan(contains_failures: bool) -> ReceiverMaintenancePlan {
    use ReceiverMaintenanceStep::*;

    if contains_failures {
        ReceiverMaintenancePlan::Contained(ServiceRetirements)
    } else {
        ReceiverMaintenancePlan::Legacy([
            PollAcquisitions,
            RetireInactive,
            RetryContained,
            ClearCompletedTimings,
            RecoverUnconfirmed,
            MaintainHandoffs,
        ])
    }
}
