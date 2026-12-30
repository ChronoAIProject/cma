#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("capacity_reconnect_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconnectAction {
    Ordinary { expected_revision: u64 },
    Recovered,
    Deferred,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CapacityReconnectEvidence<Request> {
    Ordinary { expected_revision: u64 },
    Completed(Request),
    Deferred,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CapacityReconnectPlan<Request> {
    Return(ReconnectAction),
    ConfirmAccepted(Request),
}

// Rule — CLAUDE.md §5, The database is the only authority. Ordinary reconnect is
// bound to its discovered revision. A completed carrier requires its own accepted
// recovery step, and deferred discovery sends nothing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_reconnect_plan_rule(evidence, result)))]
pub fn capacity_reconnect_plan<Request>(
    evidence: CapacityReconnectEvidence<Request>,
) -> CapacityReconnectPlan<Request> {
    match evidence {
        CapacityReconnectEvidence::Ordinary { expected_revision } => {
            CapacityReconnectPlan::Return(ReconnectAction::Ordinary { expected_revision })
        }
        CapacityReconnectEvidence::Completed(request) => {
            CapacityReconnectPlan::ConfirmAccepted(request)
        }
        CapacityReconnectEvidence::Deferred => {
            CapacityReconnectPlan::Return(ReconnectAction::Deferred)
        }
    }
}

// Rule — CLAUDE.md §5, The database is the only authority. Only the recorded
// completion of the accepted operation discharges a recovery route.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures capacity_reconnect_completion_rule(recorded_completed, result)))]
pub fn capacity_reconnect_completion(recorded_completed: Option<bool>) -> ReconnectAction {
    if recorded_completed == Some(true) {
        ReconnectAction::Recovered
    } else {
        ReconnectAction::Deferred
    }
}
