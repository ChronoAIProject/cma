verus! {

pub open spec fn slot_lease_cap(cap: LeaseCap) -> bool {
    cap.add@ == "$add"@ && cap.now@ == "$$NOW"@ && cap.millis == 120_000
}

pub open spec fn slot_claim_plan<T, Rows>(
    gate: &str, revision: i64, admission: i64, expiry: T, replaced: Option<T>, slots: Rows,
    new_fence: i64, plan: Claim<T, Rows>,
) -> bool {
    super::super::write_plan::agent_log_gate_replacement(gate, revision, admission, plan.gate)
        && plan.expression@ == "$expr"@ && plan.conjunction@ == "$and"@
        && plan.future.0@ == "$gt"@ && plan.future.1 == expiry
        && (match replaced {
            Some(observed) => plan.expired matches Some((cmp, cutoff)) && cmp@ == "$lte"@ && cutoff == observed,
            None => plan.expired.is_none(),
        })
        && plan.now@ == "$$NOW"@ && plan.set@ == "$set"@ && plan.slots_field@ == "slots"@
        && plan.literal@ == "$literal"@ && plan.slots == slots && plan.new_fence == new_fence
}

pub open spec fn slot_renewal_plan<T, Slot>(
    gate: &str, incumbent: Slot, expiry: T, renewed: T, plan: Renewal<T, Slot>,
) -> bool {
    plan.identity.0@ == "_id"@ && plan.identity.1@ == gate@
        && plan.format.0@ == "format_version"@ && plan.format.1 == 1
        && plan.slots@ == "slots"@ && plan.membership@ == "$elemMatch"@ && plan.incumbent == incumbent
        && plan.expression@ == "$expr"@ && plan.conjunction@ == "$and"@
        && plan.live.0@ == "$gt"@ && plan.live.1 == expiry
        && plan.later.0@ == "$gte"@ && plan.later.1 == renewed
        && plan.within@ == "$lte"@ && slot_lease_cap(plan.cap)
        && plan.set@ == "$set"@ && plan.existing_slots@ == "$slots"@
}

pub open spec fn slot_consumption_plan<T, Slot>(
    gate: &str, incumbent: Slot, expiry: T, holder: &str, fence: i64, plan: Consumption<T, Slot>,
) -> bool {
    plan.identity.0@ == "_id"@ && plan.identity.1@ == gate@
        && plan.format.0@ == "format_version"@ && plan.format.1 == 1
        && plan.slots@ == "slots"@ && plan.membership@ == "$elemMatch"@ && plan.incumbent == incumbent
        && plan.expression@ == "$expr"@ && plan.live.0@ == "$gt"@ && plan.live.1 == expiry
        && plan.now@ == "$$NOW"@ && plan.pull@ == "$pull"@
        && plan.holder.0@ == "holder"@ && plan.holder.1@ == holder@
        && plan.fence.0@ == "fence"@ && plan.fence.1 == fence
}

pub open spec fn slot_bounded_map<T, Input>(input: Input, fence: i64, expiry: T, plan: Bounded<T, Input>) -> bool {
    plan.map@ == "$map"@ && plan.input_field@ == "input"@ && plan.input == input
        && plan.as_field@ == "as"@ && plan.alias@ == "slot"@ && plan.in_field@ == "in"@
        && plan.condition@ == "$cond"@ && plan.equality@ == "$eq"@ && plan.source_fence@ == "$$slot.fence"@
        && plan.fence == fence && plan.merge@ == "$mergeObjects"@ && plan.source_slot@ == "$$slot"@
        && plan.expiry_field@ == "expires_at"@ && plan.minimum@ == "$min"@ && plan.proposed == expiry
        && slot_lease_cap(plan.cap)
}

}
