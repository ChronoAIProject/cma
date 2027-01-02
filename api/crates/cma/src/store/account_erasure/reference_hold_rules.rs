//! Holds for unsupported retained identity and live log-gate slots.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("reference_hold_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AttributedSubject<'a> {
    pub subject: &'a str,
    pub in_cohort: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(found =>
    ensures account_reference_first_subject_rule(observed@, found),
))]
pub fn first_attributed_subject<'a>(observed: &[AttributedSubject<'a>]) -> Option<&'a str> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observed.len(),
            forall|i: int| 0 <= i < index ==> !((#[trigger] observed@[i]).in_cohort),
        decreases observed.len() - index,
    ))]
    while index < observed.len() {
        let row = &observed[index];
        if row.in_cohort {
            return Some(row.subject);
        }
        index += 1;
    }
    None
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct GateSlot {
    pub scoped: bool,
    pub expires_at: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum GateSlots {
    Wait,
    Remove(Vec<i64>),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures account_reference_gate_slots_rule(slots@, now, plan),
))]
pub fn gate_slots(slots: &[GateSlot], now: i64) -> GateSlots {
    let mut expired = Vec::new();
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= slots.len(),
            expired@ == scoped_expiry_prefix(slots@, index as nat),
            forall|i: int| 0 <= i < index && (#[trigger] slots@[i]).scoped ==> slots@[i].expires_at <= now,
        decreases slots.len() - index,
    ))]
    while index < slots.len() {
        let slot = &slots[index];
        if slot.scoped {
            if slot.expires_at > now {
                return GateSlots::Wait;
            }
            expired.push(slot.expires_at);
        }
        #[cfg(verus_keep_ghost)]
        proof! { reveal_with_fuel(scoped_expiry_prefix, 2); }
        index += 1;
    }
    GateSlots::Remove(expired)
}

#[cfg_attr(verus_keep_ghost, verus_spec(enabled =>
    ensures account_reference_gate_rollout_rule(was_enabled, owners, agents, zero_rollout, enabled),
))]
pub fn gate_rollout_enabled(
    was_enabled: bool,
    owners: usize,
    agents: usize,
    zero_rollout: bool,
) -> bool {
    was_enabled && (owners != 0 || agents != 0 || !zero_rollout)
}
