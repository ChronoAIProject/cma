//! Decide how an owner is taken over and handed off while failures are not contained.

use super::Settlement;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("handoff_rules_spec.rs");

/// What a legacy acquisition does with the owner that this process still holds.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldOwner {
    Absent,
    Reuse,
    Replace,
    Refuse,
}

/// What the end of a legacy handoff does to the slot of its Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacySlotChange {
    Keep,
    ClearAuthority,
    Remove,
}

/// Rule — A handoff under the deadline of a drain is admitted only while the member drains and does not contain its failures.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures drain_handoff_result(contained, draining, admitted)))]
pub fn drain_handoff_is_admitted(contained: bool, draining: bool) -> bool {
    !contained && draining
}

/// Rule — A legacy cleanup is finished once its settlement is recorded or its owner was forgotten.
#[cfg_attr(verus_keep_ghost, verus_spec(finished => ensures finished_cleanup_result(settlement, forgotten, finished)))]
pub fn legacy_cleanup_is_finished(settlement: Option<Settlement>, forgotten: bool) -> bool {
    match settlement {
        Some(_) => true,
        None => forgotten,
    }
}

/// Rule — A handoff ends the pacing of its Agent only while the slot still holds this owner.
#[cfg_attr(verus_keep_ghost, verus_spec(ends => ensures ended_pacing_result(owns_slot, ends)))]
pub fn handoff_ends_pacing(owns_slot: Option<bool>) -> bool {
    match owns_slot {
        Some(owns) => owns,
        None => false,
    }
}

/// Rule — Only the slot that still holds this owner changes. It is removed unless an acquisition is kept in it.
#[cfg_attr(verus_keep_ghost, verus_spec(change => ensures legacy_slot_result(slot, change)))]
pub fn legacy_slot_change(slot: Option<(bool, bool)>) -> LegacySlotChange {
    match slot {
        Some((true, true)) => LegacySlotChange::ClearAuthority,
        Some((true, false)) => LegacySlotChange::Remove,
        Some((false, _)) => LegacySlotChange::Keep,
        None => LegacySlotChange::Keep,
    }
}

/// Rule — Held cleanups are compared with the current owners only if there are any and the member serves.
#[cfg_attr(verus_keep_ghost, verus_spec(checked => ensures checked_holds_result(held, serving, checked)))]
pub fn holds_are_checked(held: usize, serving: bool) -> bool {
    held > 0 && serving
}

/// Rule — A hold is lifted only for a held Agent whose current owner has a confirmed replacement of its receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(lifted => ensures lifted_hold_result(held, current, replaced, lifted)))]
pub fn hold_is_lifted(held: bool, current: bool, replaced: bool) -> bool {
    held && current && replaced
}

/// Rule — A cleanup stays deferred only if it was deferred and still is after the receiver of its owner was compared.
#[cfg_attr(verus_keep_ghost, verus_spec(deferred => ensures deferred_cleanup_result(before, after, deferred)))]
pub fn cleanup_stays_deferred(before: bool, after: bool) -> bool {
    before && after
}

/// Rule — A current owner is reused. One whose receiver was cancelled is replaced, and every other held owner refuses the acquisition.
#[cfg_attr(verus_keep_ghost, verus_spec(held => ensures held_owner_result(observed, held)))]
pub fn held_owner(observed: Option<(bool, bool)>) -> HeldOwner {
    match observed {
        None => HeldOwner::Absent,
        Some((true, _)) => HeldOwner::Reuse,
        Some((false, true)) => HeldOwner::Replace,
        Some((false, false)) => HeldOwner::Refuse,
    }
}

/// Rule — Only the receiver-only policy may forget an unconfirmed retirement, and only for an owner that retires without a cancelled receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(holds => ensures unconfirmed_retirement_result(contained, retiring, cancelled, holds)))]
pub fn unconfirmed_retirement_may_end(contained: bool, retiring: bool, cancelled: bool) -> bool {
    !contained && retiring && !cancelled
}
