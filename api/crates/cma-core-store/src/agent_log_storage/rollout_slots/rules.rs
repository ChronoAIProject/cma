//! Server-time guards and exact writes for Agent log preparation slots.

use super::super::write_plan::{gate_replacement, GateFence};
use crate::agent_log_reader_rules::LEASE_MILLIS;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LeaseCap {
    pub add: &'static str,
    pub now: &'static str,
    pub millis: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Claim<'a, T, Rows> {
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
    pub new_fence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_claim_plan(gate, revision, admission, slot_expiry, replaced, slots, new_fence, plan)))]
#[allow(clippy::too_many_arguments)]
pub fn claim<T, Rows>(
    gate: &str,
    revision: i64,
    admission: i64,
    slot_expiry: T,
    replaced: Option<T>,
    slots: Rows,
    new_fence: i64,
) -> Claim<'_, T, Rows> {
    Claim {
        gate: gate_replacement(gate, revision, admission),
        expression: "$expr",
        conjunction: "$and",
        future: ("$gt", slot_expiry),
        expired: match replaced {
            Some(expiry) => Some(("$lte", expiry)),
            None => None,
        },
        now: "$$NOW",
        set: "$set",
        slots_field: "slots",
        literal: "$literal",
        slots,
        new_fence,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct Renewal<'a, T, Slot> {
    pub identity: (&'static str, &'a str),
    pub format: (&'static str, i64),
    pub slots: &'static str,
    pub membership: &'static str,
    pub incumbent: Slot,
    pub expression: &'static str,
    pub conjunction: &'static str,
    pub live: (&'static str, T),
    pub later: (&'static str, T),
    pub within: &'static str,
    pub cap: LeaseCap,
    pub set: &'static str,
    pub existing_slots: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_renewal_plan(gate, incumbent, expiry, renewed, plan)))]
pub fn renewal<T, Slot>(
    gate: &str,
    incumbent: Slot,
    expiry: T,
    renewed: T,
) -> Renewal<'_, T, Slot> {
    Renewal {
        identity: ("_id", gate),
        format: ("format_version", 1),
        slots: "slots",
        membership: "$elemMatch",
        incumbent,
        expression: "$expr",
        conjunction: "$and",
        live: ("$gt", expiry),
        later: ("$gte", renewed),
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
pub struct Consumption<'a, T, Slot> {
    pub identity: (&'static str, &'a str),
    pub format: (&'static str, i64),
    pub slots: &'static str,
    pub membership: &'static str,
    pub incumbent: Slot,
    pub expression: &'static str,
    pub live: (&'static str, T),
    pub now: &'static str,
    pub pull: &'static str,
    pub holder: (&'static str, &'a str),
    pub fence: (&'static str, i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_consumption_plan(gate, incumbent, expiry, holder, fence, plan)))]
pub fn consumption<'a, T, Slot>(
    gate: &'a str,
    incumbent: Slot,
    expiry: T,
    holder: &'a str,
    fence: i64,
) -> Consumption<'a, T, Slot> {
    Consumption {
        identity: ("_id", gate),
        format: ("format_version", 1),
        slots: "slots",
        membership: "$elemMatch",
        incumbent,
        expression: "$expr",
        live: ("$gt", expiry),
        now: "$$NOW",
        pull: "$pull",
        holder: ("holder", holder),
        fence: ("fence", fence),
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

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures slot_bounded_map(input, fence, proposed, plan)))]
pub fn bounded<T, Input>(input: Input, fence: i64, proposed: T) -> Bounded<T, Input> {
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
        fence,
        merge: "$mergeObjects",
        source_slot: "$$slot",
        expiry_field: "expires_at",
        minimum: "$min",
        proposed,
        cap: LeaseCap {
            add: "$add",
            now: "$$NOW",
            millis: LEASE_MILLIS,
        },
    }
}
