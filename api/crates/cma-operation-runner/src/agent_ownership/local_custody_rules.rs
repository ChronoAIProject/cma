//! Decide how this process uses and gives up an authority that it already holds.

use super::maintenance_rules::ReceiverCancellation;
use crate::ownership::{same_owner, OwnerIdentity};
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

/// What the store's answer about an expired membership allows.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpiryAnswer {
    Confirmed,
    Again,
    Refuse(OwnershipError),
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

/// Rule — A request names the held owner only if it names this member and all four identity fields agree.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures requested_owner_result(member, held, requested, names)))]
pub fn request_names_owner(
    member: &str,
    held: OwnerIdentity<'_>,
    requested: OwnerIdentity<'_>,
) -> bool {
    requested.instance_id == member && same_owner(held, requested)
}

/// Rule — Two digests name the held owner only if the Agent digest and the owner digest both agree in every byte.
#[cfg_attr(verus_keep_ghost, verus_spec(names => ensures owner_digests_result(held_agent, held_owner, selected_agent, selected_owner, names)))]
pub fn digests_name_owner(
    held_agent: &[u8; 32],
    held_owner: &[u8; 32],
    selected_agent: &[u8; 32],
    selected_owner: &[u8; 32],
) -> bool {
    held_agent == selected_agent && held_owner == selected_owner
}

/// Rule — A cancellation ended a live receiver only if it was the one that cancelled it while live.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures ended_receiver_result(outcome, ended)))]
pub fn cancellation_ended_a_live_receiver(outcome: ReceiverCancellation) -> bool {
    match outcome {
        ReceiverCancellation::CancelledWhileLive => true,
        ReceiverCancellation::AlreadySafelyCancelled => false,
        ReceiverCancellation::NotLive => false,
    }
}

/// Rule — A confirmed receiver is named only if it is registered and no other confirmed one is.
#[cfg_attr(verus_keep_ghost, verus_spec(sole => ensures sole_registered_result(registered@, sole)))]
pub fn sole_registered(registered: &[bool]) -> Option<usize> {
    let mut found: Option<usize> = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= registered.len(),
            found matches Some(first) ==> first < index && registered@[first as int],
            forall|i: int| 0 <= i < index && #[trigger] registered@[i] ==> found == Some(i as usize),
        decreases registered.len() - index,
    ))]
    while index < registered.len() {
        if registered[index] {
            if found.is_some() {
                return None;
            }
            found = Some(index);
        }
        index += 1;
    }
    found
}

/// Rule — A confirmed receiver is the requested one only if it is registered and its digest agrees in every byte.
#[cfg_attr(verus_keep_ghost, verus_spec(requested => ensures requested_receiver_result(registered, digest, selected, requested)))]
pub fn receiver_is_requested(registered: bool, digest: &[u8; 32], selected: &[u8; 32]) -> bool {
    registered && digest == selected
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

/// Rule — Acquisitions are polled only before a drain and while no one holds their admission.
#[cfg_attr(verus_keep_ghost, verus_spec(polled => ensures polled_acquisitions_result(draining, admitted, polled)))]
pub fn acquisitions_are_polled(draining: bool, admitted: bool) -> bool {
    !draining && admitted
}

/// Rule — A poll goes on after an unavailable store, because the write stays kept. Every other error ends it unchanged.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures poll_end_result(finished, end)))]
pub fn poll_end(finished: Result<(), OwnershipError>) -> Result<(), OwnershipError> {
    match finished {
        Ok(()) => Ok(()),
        Err(OwnershipError::Unavailable(_)) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Rule — The store is asked for the expiry of a membership only after its drain and its local end.
#[cfg_attr(verus_keep_ghost, verus_spec(may => ensures asked_expiry_result(draining, expired, may)))]
pub fn expiry_may_be_confirmed(draining: bool, expired: bool) -> bool {
    draining && expired
}

/// Rule — Only the store's yes confirms an expiry. After a no it is asked again, and every error is kept.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures expiry_answer_result(answer, next)))]
pub fn expiry_answer(answer: Result<bool, OwnershipError>) -> ExpiryAnswer {
    match answer {
        Ok(true) => ExpiryAnswer::Confirmed,
        Ok(false) => ExpiryAnswer::Again,
        Err(error) => ExpiryAnswer::Refuse(error),
    }
}

/// Rule — Two digests capture an owner only if this process holds it for itself, it is the named one and it is current while the process serves.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures digest_owner_result(serving, own, named, current, holds)))]
pub fn digest_owner_may_be_captured(serving: bool, own: bool, named: bool, current: bool) -> bool {
    own && owner_may_be_captured(serving, named, current)
}
