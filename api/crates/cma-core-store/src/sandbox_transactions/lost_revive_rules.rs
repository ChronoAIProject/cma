//! Decide when a lost Revive can recover and what happens to its parked children.

use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::OpExecPhase;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("lost_revive_rules_spec.rs");

/// The lease that the paused Sandbox still holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy)]
pub struct LostReviveLease {
    pub phase: OpExecPhase,
    pub runtime_lost: bool,
}

/// Rule — A paused Sandbox recovers only without a runtime, without work in flight, and while it holds the rollback of a lost runtime.
#[cfg_attr(verus_keep_ghost, verus_spec(recovers => ensures lost_revive_recoverable_rule(paused, runtime, in_flight, lease, recovers)))]
pub fn lost_revive_recoverable(
    paused: bool,
    runtime: bool,
    in_flight: bool,
    lease: Option<LostReviveLease>,
) -> bool {
    if !paused || runtime || in_flight {
        return false;
    }
    match lease {
        Some(lease) => matches!(lease.phase, OpExecPhase::FencingRollback) && lease.runtime_lost,
        None => false,
    }
}

/// Rule — Only the Revive in flight, for a lost runtime and without a new runtime, can roll back its dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(rolls_back =>
    requires in_flight is Some ==> crate::rules::answers_one_result_for(same, in_flight->0, lease),
    ensures revive_rollback_dispatch_rule(status, runtime, in_flight, lease, same, runtime_lost, rolls_back)
))]
pub fn revive_rollback_dispatch<L>(
    status: SandboxStatus,
    runtime: bool,
    in_flight: Option<L>,
    lease: L,
    same: impl FnOnce(L, L) -> bool,
    runtime_lost: bool,
) -> bool {
    if !matches!(status, SandboxStatus::Reviving) || runtime || !runtime_lost {
        return false;
    }
    match in_flight {
        Some(current) => same(current, lease),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostReviveChild<L> {
    Install,
    Keep,
    /// Write only over this parked lease.
    Replace(L),
}

/// Rule — A child that already follows this Revive is kept. Exactly the other parked lease is replaced and a missing one is installed.
#[cfg_attr(verus_keep_ghost, verus_spec(child =>
    requires parked is Some ==> crate::rules::answers_one_result_for(same, parked->0, successor),
    ensures lost_revive_child_rule(parked, successor, same, child)
))]
pub fn lost_revive_child<L: Copy>(
    parked: Option<L>,
    successor: L,
    same: impl FnOnce(L, L) -> bool,
) -> LostReviveChild<L> {
    match parked {
        None => LostReviveChild::Install,
        Some(parked) => {
            if same(parked, successor) {
                LostReviveChild::Keep
            } else {
                LostReviveChild::Replace(parked)
            }
        }
    }
}

/// Rule — An Agent that never held an operation has no fence to compare. Every later fence is compared exactly.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures previous_admission_fence_rule(fence, admitted)))]
pub fn previous_admission_fence(fence: u64) -> Option<u64> {
    if fence == 0 {
        None
    } else {
        Some(fence)
    }
}

/// Rule — A stored event belongs to a command only when it names the exact receipt digest.
#[cfg_attr(verus_keep_ghost, verus_spec(named => ensures command_receipt_named_rule(stored, digest, named)))]
pub fn command_receipt_named(stored: Option<&str>, digest: &str) -> bool {
    match stored {
        Some(stored) => stored == digest,
        None => false,
    }
}
