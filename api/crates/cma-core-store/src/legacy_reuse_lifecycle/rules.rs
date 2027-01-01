use cma_sandbox_domain::status::SandboxStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Active,
    Pausing,
    Rotating,
    Other,
}

// Rule — Starting a Pause or rotation from Active requires checking for unfinished reuse.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == legacy_reuse_quiescence_rule(current, next)))]
pub fn requires_pending_check(current: Phase, next: Phase) -> bool {
    matches!(
        (current, next),
        (Phase::Active, Phase::Pausing | Phase::Rotating)
    )
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PendingFilter<'a> {
    pub sandbox_id: &'a str,
    pub requires_reuse_marker: bool,
    pub excluded_phase: &'static str,
}

// Rule — Match the selected Sandbox's retained reuse marker and exclude completed setup.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_reuse_pending_filter_rule(sandbox_id, result)))]
pub fn pending_filter(sandbox_id: &str) -> PendingFilter<'_> {
    PendingFilter {
        sandbox_id,
        requires_reuse_marker: true,
        excluded_phase: "ready",
    }
}

// Rule — Project the complete canonical Sandbox status to the retained reuse phase.
#[cfg_attr(verus_keep_ghost, verus_spec(phase => ensures legacy_reuse_phase_rule(status, phase)))]
pub fn phase_from_status(status: SandboxStatus) -> Phase {
    match status {
        SandboxStatus::Active => Phase::Active,
        SandboxStatus::Pausing => Phase::Pausing,
        SandboxStatus::Rotating => Phase::Rotating,
        _ => Phase::Other,
    }
}
