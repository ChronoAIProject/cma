//! Admission and refresh decisions for a late Revive receiver.

use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("revive_acquisition_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviveGrantAction {
    Refuse,
    Refresh { operation: bool, placement: bool },
    Admit,
}

/// Rule — Refresh only the short renewable authorities of a live claim, then require strict receiver coverage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    revive_late_grant(hard_ms, operation_ms, placement_ms, receiver_ms, target_ms, may_refresh, result)
))]
pub fn plan_late_revive_grant(
    hard_ms: i64,
    operation_ms: i64,
    placement_ms: i64,
    receiver_ms: i64,
    target_ms: i64,
    may_refresh: bool,
) -> ReviveGrantAction {
    if hard_ms <= receiver_ms || operation_ms <= 0 || placement_ms <= 0 {
        return ReviveGrantAction::Refuse;
    }
    let operation = operation_ms < target_ms;
    let placement = placement_ms < target_ms;
    if may_refresh && (operation || placement) {
        return ReviveGrantAction::Refresh {
            operation,
            placement,
        };
    }
    if operation_ms > receiver_ms && placement_ms > receiver_ms {
        ReviveGrantAction::Admit
    } else {
        ReviveGrantAction::Refuse
    }
}

/// Rule — Only an executing Revive for the claimed Sandbox can enter late grant acquisition.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    result == revive_acquisition_rule(is_revive, is_executing, claimed, candidate)
))]
pub fn admits_late_revive_acquisition(
    is_revive: bool,
    is_executing: bool,
    claimed: &str,
    candidate: &str,
) -> bool {
    is_revive && is_executing && claimed == candidate
}

/// Preferred durable headroom for an opted-in startup receiver challenge.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const STARTUP_RECEIVER_REFRESH_MS: u64 = 4_000;

/// Rule — Only an executing Sandbox provision, prepared claim or Revive can request the startup offer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    startup_receiver_operation_rule(is_sandbox, phase, kind, result)
))]
pub fn startup_receiver_operation(is_sandbox: bool, phase: OpExecPhase, kind: MajorOpKind) -> bool {
    is_sandbox
        && matches!(phase, OpExecPhase::Executing)
        && matches!(
            kind,
            MajorOpKind::ProvisionSandbox
                | MajorOpKind::ClaimPreparedSandbox
                | MajorOpKind::ReviveSandbox
        )
}

/// Rule — Request the startup offer only when the visible grant reaches the refresh floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    startup_receiver_opt_in_rule(eligible, remaining_ms, result)
))]
pub fn startup_receiver_opt_in(eligible: bool, remaining_ms: u64) -> bool {
    eligible && remaining_ms >= STARTUP_RECEIVER_REFRESH_MS
}
