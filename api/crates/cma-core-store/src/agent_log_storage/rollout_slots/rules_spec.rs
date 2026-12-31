verus! {

pub open spec fn preparation_gate_rule(kind: AdmissionKind, result: Option<GateName>) -> bool {
    result == match kind {
        AdmissionKind::Activation => Some(GateName::Segments),
        AdmissionKind::CapacityRecovery => Some(GateName::CapacityRecovery),
        AdmissionKind::Rollover => None,
    }
}

pub open spec fn preparation_capacity_value(name: GateName) -> usize {
    if name is Segments { 2 } else { 1 }
}

pub open spec fn preparation_capacity_rule(name: GateName, capacity: usize) -> bool {
    capacity == preparation_capacity_value(name)
}

pub open spec fn stored_preparation_slot(fence: i64, slot: SlotFacts) -> bool {
    &&& slot.holder@.len() > 0
    &&& vstd::utf8::encode_utf8(slot.holder@).len() <= 1200
    &&& slot.fingerprint.kind is Generic && slot.fingerprint.bytes@.len() == 32
    &&& 1 <= slot.fence <= fence
    &&& slot.expires_at > 0
}

pub open spec fn stored_preparation_slots_rule(
    name: GateName, fence: i64, slots: Seq<SlotFacts>, valid: bool,
) -> bool {
    valid == (slots.len() <= preparation_capacity_value(name)
        && (forall |i: int| 0 <= i < slots.len() ==> stored_preparation_slot(fence, #[trigger] slots[i]))
        && (forall |j: int, i: int| 0 <= j < i < slots.len() ==>
            (#[trigger] slots[i]).holder@ != (#[trigger] slots[j]).holder@ && slots[i].fence != slots[j].fence))
}

pub open spec fn slot_fingerprint_rule(left: &Fingerprint, right: &Fingerprint, valid: bool) -> bool {
    valid == (left.kind == right.kind && left.bytes@ == right.bytes@)
}

pub open spec fn slot_observation(
    slot: SlotFacts, holder: &str, fingerprint: &Fingerprint, observed: PreparationSlotObservation,
) -> bool {
    observed == claim_slot_observation(slot, holder, fingerprint)
}

pub open spec fn slot_observation_rule(
    slots: Seq<SlotFacts>, holder: &str, fingerprint: &Fingerprint, observed: Seq<PreparationSlotObservation>,
) -> bool {
    observed.len() == slots.len() && forall |i: int| 0 <= i < slots.len() ==>
        slot_observation(slots[i], holder, fingerprint, #[trigger] observed[i])
}

pub open spec fn claim_slot_observation(slot: SlotFacts, holder: &str, fingerprint: &Fingerprint)
    -> PreparationSlotObservation
{
    PreparationSlotObservation {
        holder_matches: slot.holder@ == holder@,
        fingerprint_matches: slot.fingerprint.kind == fingerprint.kind && slot.fingerprint.bytes@ == fingerprint.bytes@,
        expires_at: slot.expires_at,
    }
}

pub open spec fn claim_row(replace: Option<usize>, index: usize) -> ClaimRow {
    if replace == Some(index) { ClaimRow::Issued } else { ClaimRow::Existing(index) }
}

pub open spec fn claim_rows(rows: Seq<ClaimRow>, original: nat, replace: Option<usize>) -> bool {
    &&& rows.len() as int == original as int + if replace.is_none() { 1int } else { 0int }
    &&& forall |i: int| 0 <= i < original ==> #[trigger] rows[i] == claim_row(replace, i as usize)
    &&& (replace.is_none() ==> rows[original as int] == ClaimRow::Issued)
}

pub open spec fn preparation_claim_rule(
    name: GateName, slots: Seq<SlotFacts>, holder: &str, fingerprint: &Fingerprint,
    fence: i64, now: i64, result: Result<ClaimSelection, ClaimRefusal>,
) -> bool {
    use crate::agent_log_reader_rules::{preparation_slot_selection, preparation_slot_expiry, agent_log_gate_successor};
    let observed = Seq::new(slots.len(), |i: int|
        claim_slot_observation(slots[i], holder, fingerprint));
    exists |choice: PreparationSlotClaim| #[trigger] preparation_slot_selection(
        observed, now, preparation_capacity_value(name), choice,
    ) && match choice {
        PreparationSlotClaim::FingerprintConflict(_) => result is Err && result->Err_0 is Conflict,
        PreparationSlotClaim::Busy => result is Err && result->Err_0 is Busy,
        _ => match result {
            Ok(next) => {
                &&& next.slot.holder@ == holder@
                &&& next.slot.fingerprint == fingerprint
                &&& agent_log_gate_successor(fence, Some(next.slot.fence))
                &&& preparation_slot_expiry(now, Some(next.slot.expires_at))
                &&& match choice {
                    PreparationSlotClaim::Reclaim(i) => claim_rows(next.rows@, slots.len(), Some(i))
                        && next.replaced_expiry is None,
                    PreparationSlotClaim::ReplaceExpired(i) => claim_rows(next.rows@, slots.len(), Some(i))
                        && next.replaced_expiry == Some(slots[i as int].expires_at),
                    PreparationSlotClaim::Append => claim_rows(next.rows@, slots.len(), None)
                        && next.replaced_expiry is None,
                    _ => false,
                }
            },
            Err(error) => error is Invalid
                && (agent_log_gate_successor(fence, None) || preparation_slot_expiry(now, None)),
        },
    }
}

pub open spec fn preparation_permit_rule(
    name: GateName, slot: &SlotFacts, kind: AdmissionKind, id: &str,
    fingerprint: &Fingerprint, result: PermitBinding,
) -> bool {
    match result {
        PermitBinding::Invalid => kind is Rollover,
        PermitBinding::Conflict => !(kind is Rollover) && !(preparation_gate_rule(kind, Some(name))
            && slot.holder@ == id@ && slot_fingerprint_rule(&slot.fingerprint, fingerprint, true)),
        PermitBinding::Bound => preparation_gate_rule(kind, Some(name)) && slot.holder@ == id@
            && slot_fingerprint_rule(&slot.fingerprint, fingerprint, true),
    }
}

pub open spec fn returned_slot_entry(slot: SlotFacts, requested: &SlotFacts) -> bool {
    slot.holder@ == requested.holder@ && slot.fence == requested.fence
        && slot.expires_at <= requested.expires_at
        && slot_fingerprint_rule(&slot.fingerprint, &requested.fingerprint, true)
}

pub open spec fn returned_slot_index_rule(
    slots: Seq<SlotFacts>, requested: &SlotFacts, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < slots.len() && returned_slot_entry(slots[index as int], requested)
            && (forall |i: int| 0 <= i < index ==> !returned_slot_entry(#[trigger] slots[i], requested)),
        None => forall |i: int| 0 <= i < slots.len() ==> !returned_slot_entry(#[trigger] slots[i], requested),
    }
}

pub open spec fn preparation_renewal_rule<F>(
    slot: Slot<&F, i64>, now: i64, result: Option<Slot<&F, i64>>,
) -> bool {
    use crate::agent_log_reader_rules::preparation_slot_expiry;
    match result {
        Some(renewed) => renewed.holder@ == slot.holder@ && renewed.fingerprint == slot.fingerprint
            && renewed.fence == slot.fence && preparation_slot_expiry(now, Some(renewed.expires_at)),
        None => preparation_slot_expiry(now, None),
    }
}

pub open spec fn slot_write_driver_rule<Driver>(
    failure: SlotWriteFailure<Driver>, result: Option<Driver>,
) -> bool {
    result == match failure {
        SlotWriteFailure::Encoding => None,
        SlotWriteFailure::Driver(error) => Some(error),
    }
}

pub open spec fn slot_lease_cap(cap: LeaseCap) -> bool {
    cap.add@ == "$add"@ && cap.now@ == "$$NOW"@ && cap.millis == 120_000
}

pub open spec fn slot_claim_plan<Fingerprint, T, Rows>(
    gate: &str, revision: i64, admission: i64, slot: &Slot<Fingerprint, T>,
    replaced: Option<T>, slots: Rows, plan: Claim<Fingerprint, T, Rows>,
) -> bool {
    super::super::write_plan::agent_log_gate_replacement(gate, revision, admission, plan.gate)
        && plan.expression@ == "$expr"@ && plan.conjunction@ == "$and"@
        && plan.future.0@ == "$gt"@ && plan.future.1 == slot.expires_at
        && (match replaced {
            Some(observed) => plan.expired matches Some((cmp, cutoff)) && cmp@ == "$lte"@ && cutoff == observed,
            None => plan.expired.is_none(),
        })
        && plan.now@ == "$$NOW"@ && plan.set@ == "$set"@ && plan.slots_field@ == "slots"@
        && plan.literal@ == "$literal"@ && plan.slots == slots
        && plan.slot == slot && plan.new_fence == slot.fence
}

pub open spec fn slot_renewal_plan<Fingerprint, T>(
    gate: &str, incumbent: &Slot<Fingerprint, T>, renewed: &Slot<Fingerprint, T>,
    plan: Renewal<Fingerprint, T>,
) -> bool {
    plan.identity.0@ == "_id"@ && plan.identity.1@ == gate@
        && plan.format.0@ == "format_version"@ && plan.format.1 == 1
        && plan.slots@ == "slots"@ && plan.membership@ == "$elemMatch"@ && plan.incumbent == incumbent
        && plan.expression@ == "$expr"@ && plan.conjunction@ == "$and"@
        && plan.live.0@ == "$gt"@ && plan.live.1 == incumbent.expires_at
        && plan.later.0@ == "$gte"@ && plan.later.1 == renewed.expires_at
        && plan.renewed == renewed
        && plan.within@ == "$lte"@ && slot_lease_cap(plan.cap)
        && plan.set@ == "$set"@ && plan.existing_slots@ == "$slots"@
}

pub open spec fn slot_consumption_plan<Fingerprint, T>(
    gate: &str, incumbent: &Slot<Fingerprint, T>, plan: Consumption<Fingerprint, T>,
) -> bool {
    plan.identity.0@ == "_id"@ && plan.identity.1@ == gate@
        && plan.format.0@ == "format_version"@ && plan.format.1 == 1
        && plan.slots@ == "slots"@ && plan.membership@ == "$elemMatch"@ && plan.incumbent == incumbent
        && plan.expression@ == "$expr"@ && plan.live.0@ == "$gt"@ && plan.live.1 == incumbent.expires_at
        && plan.now@ == "$$NOW"@ && plan.pull@ == "$pull"@
        && plan.holder.0@ == "holder"@ && plan.holder.1@ == incumbent.holder@
        && plan.fence.0@ == "fence"@ && plan.fence.1 == incumbent.fence
}

pub open spec fn slot_bounded_map<Fingerprint, T, Input>(
    input: Input, slot: &Slot<Fingerprint, T>, plan: Bounded<T, Input>,
) -> bool {
    plan.map@ == "$map"@ && plan.input_field@ == "input"@ && plan.input == input
        && plan.as_field@ == "as"@ && plan.alias@ == "slot"@ && plan.in_field@ == "in"@
        && plan.condition@ == "$cond"@ && plan.equality@ == "$eq"@ && plan.source_fence@ == "$$slot.fence"@
        && plan.fence == slot.fence && plan.merge@ == "$mergeObjects"@ && plan.source_slot@ == "$$slot"@
        && plan.expiry_field@ == "expires_at"@ && plan.minimum@ == "$min"@ && plan.proposed == slot.expires_at
        && slot_lease_cap(plan.cap)
}

}
