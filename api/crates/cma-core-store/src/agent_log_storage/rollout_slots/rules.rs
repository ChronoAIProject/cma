//! Server-time guards and exact writes for Agent log preparation slots.

use super::super::write_plan::{gate_replacement, GateFence};
use crate::agent_log_reader_rules::LEASE_MILLIS;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct Slot<Fingerprint, Expiry> {
    pub holder: String,
    pub fingerprint: Fingerprint,
    pub fence: i64,
    pub expires_at: Expiry,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LeaseCap {
    pub add: &'static str,
    pub now: &'static str,
    pub millis: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Claim<'a, Fingerprint, T, Rows> {
    pub gate: GateFence<'a>,
    pub expression: &'static str,
    pub conjunction: &'static str,
    pub future: (&'static str, T),
    pub expired: Option<(&'static str, T)>,
    pub now: &'static str,
    pub set: &'static str,
    pub slots_field: &'static str,
    pub literal: &'static str,
    pub slots: Rows,
    pub slot: &'a Slot<Fingerprint, T>,
    pub new_fence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_claim_plan(gate, revision, admission, slot, replaced, slots, plan)))]
pub fn claim<'a, Fingerprint, T: Copy, Rows>(
    gate: &'a str,
    revision: i64,
    admission: i64,
    slot: &'a Slot<Fingerprint, T>,
    replaced: Option<T>,
    slots: Rows,
) -> Claim<'a, Fingerprint, T, Rows> {
    Claim {
        gate: gate_replacement(gate, revision, admission),
        expression: "$expr",
        conjunction: "$and",
        future: ("$gt", slot.expires_at),
        expired: match replaced {
            Some(expiry) => Some(("$lte", expiry)),
            None => None,
        },
        now: "$$NOW",
        set: "$set",
        slots_field: "slots",
        literal: "$literal",
        slots,
        slot,
        new_fence: slot.fence,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Renewal<'a, Fingerprint, T> {
    pub identity: (&'static str, &'a str),
    pub format: (&'static str, i64),
    pub slots: &'static str,
    pub membership: &'static str,
    pub incumbent: &'a Slot<Fingerprint, T>,
    pub renewed: &'a Slot<Fingerprint, T>,
    pub expression: &'static str,
    pub conjunction: &'static str,
    pub live: (&'static str, T),
    pub later: (&'static str, T),
    pub within: &'static str,
    pub cap: LeaseCap,
    pub set: &'static str,
    pub existing_slots: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_renewal_plan(gate, incumbent, renewed, plan)))]
pub fn renewal<'a, Fingerprint, T: Copy>(
    gate: &'a str,
    incumbent: &'a Slot<Fingerprint, T>,
    renewed: &'a Slot<Fingerprint, T>,
) -> Renewal<'a, Fingerprint, T> {
    Renewal {
        identity: ("_id", gate),
        format: ("format_version", 1),
        slots: "slots",
        membership: "$elemMatch",
        incumbent,
        renewed,
        expression: "$expr",
        conjunction: "$and",
        live: ("$gt", incumbent.expires_at),
        later: ("$gte", renewed.expires_at),
        within: "$lte",
        cap: LeaseCap {
            add: "$add",
            now: "$$NOW",
            millis: LEASE_MILLIS,
        },
        set: "$set",
        existing_slots: "$slots",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Consumption<'a, Fingerprint, T> {
    pub identity: (&'static str, &'a str),
    pub format: (&'static str, i64),
    pub slots: &'static str,
    pub membership: &'static str,
    pub incumbent: &'a Slot<Fingerprint, T>,
    pub expression: &'static str,
    pub live: (&'static str, T),
    pub now: &'static str,
    pub pull: &'static str,
    pub holder: (&'static str, &'a str),
    pub fence: (&'static str, i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_consumption_plan(gate, incumbent, plan)))]
pub fn consumption<'a, Fingerprint, T: Copy>(
    gate: &'a str,
    incumbent: &'a Slot<Fingerprint, T>,
) -> Consumption<'a, Fingerprint, T> {
    Consumption {
        identity: ("_id", gate),
        format: ("format_version", 1),
        slots: "slots",
        membership: "$elemMatch",
        incumbent,
        expression: "$expr",
        live: ("$gt", incumbent.expires_at),
        now: "$$NOW",
        pull: "$pull",
        holder: ("holder", incumbent.holder.as_str()),
        fence: ("fence", incumbent.fence),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Bounded<T, Input> {
    pub map: &'static str,
    pub input_field: &'static str,
    pub input: Input,
    pub as_field: &'static str,
    pub alias: &'static str,
    pub in_field: &'static str,
    pub condition: &'static str,
    pub equality: &'static str,
    pub source_fence: &'static str,
    pub fence: i64,
    pub merge: &'static str,
    pub source_slot: &'static str,
    pub expiry_field: &'static str,
    pub minimum: &'static str,
    pub proposed: T,
    pub cap: LeaseCap,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_bounded_map(input, slot, plan)))]
pub fn bounded<Fingerprint, T: Copy, Input>(
    input: Input,
    slot: &Slot<Fingerprint, T>,
) -> Bounded<T, Input> {
    Bounded {
        map: "$map",
        input_field: "input",
        input,
        as_field: "as",
        alias: "slot",
        in_field: "in",
        condition: "$cond",
        equality: "$eq",
        source_fence: "$$slot.fence",
        fence: slot.fence,
        merge: "$mergeObjects",
        source_slot: "$$slot",
        expiry_field: "expires_at",
        minimum: "$min",
        proposed: slot.expires_at,
        cap: LeaseCap {
            add: "$add",
            now: "$$NOW",
            millis: LEASE_MILLIS,
        },
    }
}
