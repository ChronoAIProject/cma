//! Exact replay and fresh admission decisions for an owner Credit Pause.

use super::{CreditPauseCoordinates, CreditPauseSnapshot, CreditStopAction};
use crate::{lease::MajorOpKind, status::SandboxStatus};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pause_admission_spec.rs");

// Rule — Only a Pause request can begin a credit Pause transaction.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures credit_pause_action_rule(action, allowed)))]
pub fn credit_pause_action_allowed(action: &CreditStopAction) -> bool {
    matches!(action, CreditStopAction::Pause)
}

// Rule — Check the original Sandbox identity, birth and high-water generation before inspecting its retained Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures credit_pause_incarnation_rule(target, observed, accepted)))]
pub fn credit_pause_incarnation_matches(
    target: CreditPauseCoordinates<'_>,
    observed: CreditPauseSnapshot<'_>,
) -> bool {
    observed.payer == target.payer
        && observed.sandbox == target.sandbox
        && observed.created_at == target.created_at
        && observed.retired_at.is_none()
        && observed.generation_high_water == target.generation
}

// Rule — An exact credit-owned Pause in progress or completed can replay its original operation.
#[cfg_attr(verus_keep_ghost, verus_spec(replay => ensures credit_pause_retained_replay_rule(status, cause, operation, expected, replay)))]
pub fn credit_pause_retained_replay(
    status: SandboxStatus,
    cause: Option<&str>,
    operation: Option<(MajorOpKind, &str)>,
    expected: &str,
) -> bool {
    matches!(status, SandboxStatus::Pausing | SandboxStatus::Paused)
        && matches!(cause, Some(value) if value == "credit_stop")
        && matches!(operation, Some((MajorOpKind::PauseSandbox, id)) if id == expected)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreditPauseFreshRoute {
    TargetChanged,
    PendingDrain,
    Stage,
}

// Rule — Refuse organizational custody before considering lifecycle eligibility for a fresh owner Pause.
#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures credit_pause_fresh_route_rule(personal, eligible, route)))]
pub fn credit_pause_fresh_route(personal: Option<bool>, eligible: bool) -> CreditPauseFreshRoute {
    if matches!(personal, Some(false)) {
        CreditPauseFreshRoute::TargetChanged
    } else if eligible {
        CreditPauseFreshRoute::Stage
    } else {
        CreditPauseFreshRoute::PendingDrain
    }
}

// Rule — Initialize a zero epoch only without an existing lifecycle operation. Preserve a positive epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(epoch => ensures credit_pause_owner_epoch_rule(stored, has_lease, epoch)))]
pub fn credit_pause_owner_epoch(stored: u64, has_lease: bool) -> Option<u64> {
    match (stored, has_lease) {
        (0, true) => None,
        (0, false) => Some(1),
        (epoch, _) => Some(epoch),
    }
}
