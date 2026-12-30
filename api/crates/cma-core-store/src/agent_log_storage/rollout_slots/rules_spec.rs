verus! {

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
