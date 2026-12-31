use cma_core_store::agent_log_storage::rollout_slots::rules::{bounded, claim, consumption, renewal, Slot};
use vstd::prelude::*;

verus! {

pub fn claim_uses_exact_gate_and_both_expiry_arms(gate: &str, holder: String) {
    let slot = Slot { holder, fingerprint: 7u8, fence: 9, expires_at: 122_000i64 };
    let first = claim(gate, 3, 8, &slot, None, 4u8);
    let replacement = claim(gate, 3, 8, &slot, Some(121_000), 4u8);
    let ghost exact = first.expired.is_none()
        && replacement.gate.identity.0@ == "_id"@ && replacement.gate.identity.1@ == gate@
        && replacement.gate.format.1 == 1 && replacement.gate.revision.1 == 3 && replacement.gate.admission.1 == 8
        && replacement.expression@ == "$expr"@ && replacement.conjunction@ == "$and"@
        && replacement.future.0@ == "$gt"@ && replacement.future.1 == 122_000
        && (replacement.expired matches Some((cmp, when)) && cmp@ == "$lte"@ && when == 121_000)
        && replacement.now@ == "$$NOW"@ && replacement.set@ == "$set"@
        && replacement.slots_field@ == "slots"@ && replacement.literal@ == "$literal"@
        && replacement.slots == 4 && replacement.slot == slot && replacement.new_fence == 9;
    assert(exact); // checks slot_claim_plan with rollout_slot_plan_client::claim_uses_exact_gate_and_both_expiry_arms in agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
}

pub fn renewal_is_live_nondecreasing_and_capped(gate: &str, holder: String, renewed_holder: String) {
    let incumbent = Slot { holder, fingerprint: 4u8, fence: 9, expires_at: 120_000i64 };
    let proposed = Slot { holder: renewed_holder, fingerprint: 4u8, fence: 9, expires_at: 120_000i64 };
    let plan = renewal(gate, &incumbent, &proposed);
    let ghost exact = plan.identity.0@ == "_id"@ && plan.identity.1@ == gate@
        && plan.format.0@ == "format_version"@ && plan.format.1 == 1
        && plan.slots@ == "slots"@ && plan.membership@ == "$elemMatch"@ && plan.incumbent == incumbent
        && plan.expression@ == "$expr"@ && plan.conjunction@ == "$and"@
        && plan.live.0@ == "$gt"@ && plan.live.1 == 120_000
        && plan.later.0@ == "$gte"@ && plan.later.1 == 120_000 && plan.within@ == "$lte"@ && plan.renewed == proposed
        && plan.cap.add@ == "$add"@ && plan.cap.now@ == "$$NOW"@ && plan.cap.millis == 120_000
        && plan.set@ == "$set"@ && plan.existing_slots@ == "$slots"@;
    assert(exact); // checks slot_renewal_plan with rollout_slot_plan_client::renewal_is_live_nondecreasing_and_capped in agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
}

pub fn consumption_removes_only_the_live_holder_and_fence(gate: &str, holder: String) {
    let ghost original_holder = holder@;
    let slot = Slot { holder, fingerprint: 7u8, fence: 9, expires_at: 91i64 };
    let plan = consumption(gate, &slot);
    let ghost exact = plan.identity.0@ == "_id"@ && plan.identity.1@ == gate@
        && plan.format.0@ == "format_version"@ && plan.format.1 == 1
        && plan.slots@ == "slots"@ && plan.membership@ == "$elemMatch"@ && plan.incumbent == slot
        && plan.expression@ == "$expr"@ && plan.live.0@ == "$gt"@ && plan.live.1 == 91
        && plan.now@ == "$$NOW"@ && plan.pull@ == "$pull"@
        && plan.holder.0@ == "holder"@ && plan.holder.1@ == original_holder
        && plan.fence.0@ == "fence"@ && plan.fence.1 == 9;
    assert(exact); // checks slot_consumption_plan with rollout_slot_plan_client::consumption_removes_only_the_live_holder_and_fence in agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
}

pub fn bounded_slots_updates_matching_fence_with_the_minimum(holder: String) {
    let slot = Slot { holder, fingerprint: 7u8, fence: 9, expires_at: 130_000i64 };
    let plan = bounded(4u8, &slot);
    let ghost exact = plan.map@ == "$map"@ && plan.input_field@ == "input"@ && plan.input == 4
        && plan.as_field@ == "as"@ && plan.alias@ == "slot"@ && plan.in_field@ == "in"@
        && plan.condition@ == "$cond"@ && plan.equality@ == "$eq"@
        && plan.source_fence@ == "$$slot.fence"@ && plan.fence == 9
        && plan.merge@ == "$mergeObjects"@ && plan.source_slot@ == "$$slot"@
        && plan.expiry_field@ == "expires_at"@ && plan.minimum@ == "$min"@ && plan.proposed == 130_000
        && plan.cap.add@ == "$add"@ && plan.cap.now@ == "$$NOW"@ && plan.cap.millis == 120_000;
    assert(exact); // checks slot_bounded_map with rollout_slot_plan_client::bounded_slots_updates_matching_fence_with_the_minimum in agent_log_strand_c::preparation_slot_commands_preserve_server_time_and_literal_data
}

}
