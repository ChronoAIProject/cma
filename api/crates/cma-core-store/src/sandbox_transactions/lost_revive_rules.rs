//! Decide when a lost Revive can recover and what happens to its parked children.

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

/// Rule — Only the current Revive of a lost runtime that has no new runtime can roll back its dispatch.
#[cfg_attr(verus_keep_ghost, verus_spec(rolls_back => ensures revive_rollback_dispatch_rule(reviving, runtime, current, runtime_lost, rolls_back)))]
pub fn revive_rollback_dispatch(
    reviving: bool,
    runtime: bool,
    current: bool,
    runtime_lost: bool,
) -> bool {
    reviving && !runtime && current && runtime_lost
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LostReviveChild {
    Install,
    Keep,
    Replace,
}

/// Rule — A child that already follows this Revive is kept. Another parked lease is replaced and a missing one is installed.
#[cfg_attr(verus_keep_ghost, verus_spec(child => ensures lost_revive_child_rule(parked_is_successor, child)))]
pub fn lost_revive_child(parked_is_successor: Option<bool>) -> LostReviveChild {
    match parked_is_successor {
        None => LostReviveChild::Install,
        Some(true) => LostReviveChild::Keep,
        Some(false) => LostReviveChild::Replace,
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
