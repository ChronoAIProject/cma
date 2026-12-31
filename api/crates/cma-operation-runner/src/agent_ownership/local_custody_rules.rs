//! Decide how this process uses and gives up an authority that it already holds.

use cma_sandbox_domain::ownership::OwnershipError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("local_custody_rules_spec.rs");

/// What a request to activate a prepared member does.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivationStart {
    Register,
    AlreadyActive,
    Refuse,
}

/// How one background attempt to retire an owner ended.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RetirementEnd<Settled> {
    Settled(Settled),
    Pending(OwnershipError),
    Refused(OwnershipError),
}

/// Rule — Only the exact and current owner of a serving process may be captured.
#[cfg_attr(verus_keep_ghost, verus_spec(captured => ensures captured_owner_result(serving, same_owner, current, captured)))]
pub fn owner_may_be_captured(serving: bool, same_owner: bool, current: bool) -> bool {
    serving && same_owner && current
}

/// Rule — A captured owner stands for an authority only while it is that same authority and still current.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures captured_owner_holds_result(same_authority, current, holds)))]
pub fn captured_owner_holds(same_authority: bool, current: bool) -> bool {
    same_authority && current
}

/// Rule — The receivers of a captured owner are readable only while its failures are contained and it is current.
#[cfg_attr(verus_keep_ghost, verus_spec(readable => ensures readable_receivers_result(contained, current, readable)))]
pub fn captured_receivers_are_readable(contained: bool, current: bool) -> bool {
    contained && current
}

/// Rule — An answer names a receiver only if it is the only one.
#[cfg_attr(verus_keep_ghost, verus_spec(sole => ensures sole_receiver_result(first, more, sole)))]
pub fn sole_receiver<Receiver>(first: Option<Receiver>, more: bool) -> Option<Receiver> {
    if more {
        None
    } else {
        first
    }
}

/// Rule — A revoke fault is armed only on a current owner, and never over a fault that is still held.
#[cfg_attr(verus_keep_ghost, verus_spec(arm => ensures armed_fault_result(current, held, arm)))]
pub fn fault_may_be_armed(current: bool, held: bool) -> bool {
    current && !held
}

/// Rule — A drain or a failure refuses activation. Only an unregistered member is registered. A registered one is active only while it serves.
#[cfg_attr(verus_keep_ghost, verus_spec(start => ensures activation_start_result(draining, failed, registered, serving, start)))]
pub fn activation_start(
    draining: bool,
    failed: bool,
    registered: bool,
    serving: bool,
) -> ActivationStart {
    if draining || failed {
        ActivationStart::Refuse
    } else if !registered {
        ActivationStart::Register
    } else if serving {
        ActivationStart::AlreadyActive
    } else {
        ActivationStart::Refuse
    }
}

/// Rule — Shutdown settles a retained authority only after the drain has started.
#[cfg_attr(verus_keep_ghost, verus_spec(may => ensures shutdown_settlement_result(draining, may)))]
pub fn shutdown_may_settle(draining: bool) -> bool {
    draining
}

/// Rule — A retirement that finds the store unavailable stays pending. Every other error is refused, and only a settlement ends it.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures retirement_end_result(result, end)))]
pub fn retirement_end<Settled>(result: Result<Settled, OwnershipError>) -> RetirementEnd<Settled> {
    match result {
        Ok(settled) => RetirementEnd::Settled(settled),
        Err(OwnershipError::Unavailable(cause)) => {
            RetirementEnd::Pending(OwnershipError::Unavailable(cause))
        }
        Err(error) => RetirementEnd::Refused(error),
    }
}

/// Rule — A retained authority is quarantined if a receiver failed to settle or the store refused. Otherwise its cleanup is pending.
#[cfg_attr(verus_keep_ghost, verus_spec(quarantined => ensures quarantine_result(receiver_failed, *error, quarantined)))]
pub fn cleanup_is_quarantined(receiver_failed: bool, error: &OwnershipError) -> bool {
    match error {
        OwnershipError::Unavailable(_) => receiver_failed,
        _ => true,
    }
}

/// Rule — Batch maintenance runs only if it is requested and the store supports it.
#[cfg_attr(verus_keep_ghost, verus_spec(runs => ensures batch_maintenance_result(requested, supported, runs)))]
pub fn batch_maintenance_runs(requested: bool, supported: bool) -> bool {
    requested && supported
}
