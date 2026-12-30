//! Server-time guards and exact writes for Agent log preparation slots.

use super::super::{
    publication_admission::rules::{AdmissionKind, DigestKind, Fingerprint, GateName},
    write_plan::{gate_replacement, GateFence},
};
use crate::{
    agent_log_reader_rules::{
        gate_successor_revision, preparation_expiry, preparation_slot_matches,
        select_preparation_slot, PreparationSlotClaim, PreparationSlotObservation, LEASE_MILLIS,
    },
    rules::segment_digest_shape,
};
#[allow(unused_imports)]
use serde::{Deserialize, Serialize};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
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

// Rule — Activation and recovery reserve slots from their own gates. Rollover has no slot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preparation_gate_rule(kind, result)))]
pub fn preparation_gate(kind: AdmissionKind) -> Option<GateName> {
    match kind {
        AdmissionKind::Activation => Some(GateName::Segments),
        AdmissionKind::CapacityRecovery => Some(GateName::CapacityRecovery),
        AdmissionKind::Rollover => None,
    }
}

// Rule — Regular preparation admits two slots and capacity recovery admits one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preparation_capacity_rule(name, result)))]
pub fn preparation_capacity(name: GateName) -> usize {
    match name {
        GateName::Segments => 2,
        GateName::CapacityRecovery => 1,
    }
}

/// Borrowed fields from one stored or requested slot.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SlotFacts<'a> {
    pub holder: &'a str,
    pub fingerprint: Fingerprint<'a>,
    pub fence: i64,
    pub expires_at: i64,
}

// Rule — Keep only valid stored slots and refuse any repeated holder or write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_preparation_slots_rule(name, fence, slots@, result)))]
pub fn stored_preparation_slots_valid(name: GateName, fence: i64, slots: &[SlotFacts<'_>]) -> bool {
    if slots.len() > preparation_capacity(name) {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant slots.len() <= preparation_capacity_value(name),
            forall |i: int| 0 <= i < index ==> stored_preparation_slot(fence, #[trigger] slots@[i]),
            forall |i: int, j: int| 0 <= j < i < index ==>
                (#[trigger] slots@[i]).holder@ != (#[trigger] slots@[j]).holder@
                && slots@[i].fence != slots@[j].fence,
    ))]
    for index in 0..slots.len() {
        let slot = &slots[index];
        if slot.holder.is_empty()
            || slot.holder.as_bytes().len() > 1200
            || !segment_digest_shape(
                matches!(slot.fingerprint.kind, DigestKind::Generic),
                slot.fingerprint.bytes.len(),
            )
            || slot.fence < 1
            || slot.fence > fence
            || slot.expires_at <= 0
        {
            return false;
        }
        #[cfg_attr(verus_keep_ghost, verus_spec(
            invariant index < slots.len(), *slot == slots@[index as int],
                stored_preparation_slot(fence, slots@[index as int]),
                forall |j: int| 0 <= j < prior ==>
                    slot.holder@ != (#[trigger] slots@[j]).holder@ && slot.fence != slots@[j].fence,
        ))]
        for prior in 0..index {
            let other = &slots[prior];
            if slot.holder == other.holder || slot.fence == other.fence {
                #[cfg(verus_keep_ghost)]
                ::vstd::prelude::proof! {
                    let i = index as int;
                    let j = prior as int;
                    assert(0 <= j < i < slots@.len());
                    assert(slots@[i].holder@ == slots@[j].holder@
                        || slots@[i].fence == slots@[j].fence);
                    assert(!(forall |later: int, earlier: int|
                        0 <= earlier < later < slots@.len() ==>
                            (#[trigger] slots@[later]).holder@ != (#[trigger] slots@[earlier]).holder@
                                && slots@[later].fence != slots@[earlier].fence));
                }
                return false;
            }
        }
    }
    true
}

// Rule — Compare the actual binary subtype and every fingerprint byte.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures slot_fingerprint_rule(left, right, valid)))]
pub fn slot_fingerprint_matches(left: &Fingerprint<'_>, right: &Fingerprint<'_>) -> bool {
    let subtype_matches = match (left.kind, right.kind) {
        (DigestKind::Generic, DigestKind::Generic) => true,
        (DigestKind::Reserved(left), DigestKind::Reserved(right))
        | (DigestKind::UserDefined(left), DigestKind::UserDefined(right))
        | (DigestKind::Driver(left), DigestKind::Driver(right)) => left == right,
        _ => false,
    };
    if !subtype_matches || left.bytes.len() != right.bytes.len() {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant left.kind == right.kind, left.bytes.len() == right.bytes.len(),
            forall |i: int| 0 <= i < index ==> left.bytes@[i] == right.bytes@[i],
    ))]
    for index in 0..left.bytes.len() {
        if left.bytes[index] != right.bytes[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! { assert(left.bytes@ != right.bytes@); }
            return false;
        }
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(left.bytes@ =~= right.bytes@); }
    true
}

// Rule — Compare each stored slot with the exact requested holder and fingerprint.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_observation_rule(slots@, holder, fingerprint, result@)))]
pub fn slot_observations(
    slots: &[SlotFacts<'_>],
    holder: &str,
    fingerprint: &Fingerprint<'_>,
) -> Vec<PreparationSlotObservation> {
    let mut observations = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant observations.len() == index,
            forall |i: int| 0 <= i < index ==>
                slot_observation(slots@[i], holder, fingerprint, #[trigger] observations@[i]),
    ))]
    for index in 0..slots.len() {
        let slot = &slots[index];
        observations.push(PreparationSlotObservation {
            holder_matches: slot.holder == holder,
            fingerprint_matches: slot_fingerprint_matches(&slot.fingerprint, fingerprint),
            expires_at: slot.expires_at,
        });
    }
    observations
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ClaimRefusal {
    Conflict,
    Busy,
    Invalid,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimSelection<'a> {
    pub rows: Vec<ClaimRow>,
    pub slot: Slot<&'a Fingerprint<'a>, i64>,
    pub replaced_expiry: Option<i64>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimRow {
    Existing(usize),
    Issued,
}

// Rule — Select the exact holder or expired position before testing the successor fence and time.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    preparation_claim_rule(name, slots@, holder, fingerprint, fence, now, result),
))]
pub fn prepare_claim<'a>(
    name: GateName,
    slots: &[SlotFacts<'_>],
    holder: &str,
    fingerprint: &'a Fingerprint<'a>,
    fence: i64,
    now: i64,
) -> Result<ClaimSelection<'a>, ClaimRefusal> {
    let observations = slot_observations(slots, holder, fingerprint);
    let choice = select_preparation_slot(&observations, now, preparation_capacity(name));
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(observations@ =~= Seq::new(slots@.len(), |i: int|
            claim_slot_observation(slots@[i], holder, fingerprint)));
    }
    let (replace, replaced_expiry) = match choice {
        PreparationSlotClaim::Reclaim(index) => (Some(index), None),
        PreparationSlotClaim::ReplaceExpired(index) => (Some(index), Some(slots[index].expires_at)),
        PreparationSlotClaim::Append => (None, None),
        PreparationSlotClaim::FingerprintConflict(_) => return Err(ClaimRefusal::Conflict),
        PreparationSlotClaim::Busy => return Err(ClaimRefusal::Busy),
    };
    let fence = gate_successor_revision(fence).ok_or(ClaimRefusal::Invalid)?;
    let expires_at = preparation_expiry(now).ok_or(ClaimRefusal::Invalid)?;
    let mut rows = Vec::new();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant rows.len() == index,
            forall |i: int| 0 <= i < index ==> #[trigger] rows@[i] == claim_row(replace, i as usize),
    ))]
    for index in 0..slots.len() {
        rows.push(if replace == Some(index) {
            ClaimRow::Issued
        } else {
            ClaimRow::Existing(index)
        });
    }
    if replace.is_none() {
        rows.push(ClaimRow::Issued);
    }
    Ok(ClaimSelection {
        rows,
        replaced_expiry,
        slot: Slot {
            holder: holder.to_owned(),
            fingerprint,
            fence,
            expires_at,
        },
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum PermitBinding {
    Bound,
    Invalid,
    Conflict,
}

// Rule — Rollover has no permit. Other admissions require the exact gate, receipt ID and digest.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    preparation_permit_rule(name, slot, kind, id, fingerprint, result),
))]
pub fn bind_preparation_permit(
    name: GateName,
    slot: &SlotFacts<'_>,
    kind: AdmissionKind,
    id: &str,
    fingerprint: &Fingerprint<'_>,
) -> PermitBinding {
    let Some(gate) = preparation_gate(kind) else {
        return PermitBinding::Invalid;
    };
    let same_gate = matches!(
        (name, gate),
        (GateName::Segments, GateName::Segments)
            | (GateName::CapacityRecovery, GateName::CapacityRecovery)
    );
    if !same_gate || slot.holder != id || !slot_fingerprint_matches(&slot.fingerprint, fingerprint)
    {
        return PermitBinding::Conflict;
    }
    PermitBinding::Bound
}

// Rule — The first matching postimage must have the exact authority and an expiry within the request.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures returned_slot_index_rule(slots@, requested, result)))]
pub fn returned_slot_index(slots: &[SlotFacts<'_>], requested: &SlotFacts<'_>) -> Option<usize> {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall |i: int| 0 <= i < index ==> !returned_slot_entry(#[trigger] slots@[i], requested),
    ))]
    for index in 0..slots.len() {
        let slot = &slots[index];
        if preparation_slot_matches(
            (slot.holder, slot.fence, slot.expires_at),
            (requested.holder, requested.fence, requested.expires_at),
            slot_fingerprint_matches(&slot.fingerprint, &requested.fingerprint),
        ) {
            return Some(index);
        }
    }
    None
}

// Rule — Renew the requested expiry and retain the original holder, fingerprint and write fence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preparation_renewal_rule(slot, now, result)))]
pub fn renewed_preparation_slot<'a, F>(
    slot: Slot<&'a F, i64>,
    now: i64,
) -> Option<Slot<&'a F, i64>> {
    Some(Slot {
        holder: slot.holder,
        fingerprint: slot.fingerprint,
        fence: slot.fence,
        expires_at: preparation_expiry(now)?,
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug)]
pub enum SlotWriteFailure<Driver> {
    Encoding,
    Driver(Driver),
}

// Rule — Keep the exact driver payload. Only the BSON encoding refusal has no driver error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures slot_write_driver_rule(failure, result)))]
pub fn slot_write_driver<Driver>(failure: SlotWriteFailure<Driver>) -> Option<Driver> {
    match failure {
        SlotWriteFailure::Encoding => None,
        SlotWriteFailure::Driver(error) => Some(error),
    }
}
