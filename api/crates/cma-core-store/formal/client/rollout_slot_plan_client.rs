use cma_core_store::agent_log_storage::rollout_slots::rules::{bounded, claim, consumption, renewal, Slot};
use cma_core_store::agent_log_storage::{
    publication_admission::rules::{AdmissionKind, DigestKind, Fingerprint, GateName},
    rollout_slots::rules::{
        bind_preparation_permit, preparation_capacity, preparation_gate, prepare_claim,
        renewed_preparation_slot, returned_slot_index, slot_fingerprint_matches, slot_observations,
        slot_write_driver, stored_preparation_slots_valid, ClaimRow, SlotFacts,
        SlotWriteFailure,
    },
};
use cma_core_store::agent_log_reader_rules::{preparation_slot_selection, PreparationSlotClaim};
use cma_core_store::agent_log_storage::rollout_slots::rules::claim_slot_observation;
use vstd::prelude::*;
use vstd::utf8::encode_utf8;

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

pub fn exact_gate_and_capacity() {
    let rollover = preparation_gate(AdmissionKind::Rollover);
    let recovery = preparation_gate(AdmissionKind::CapacityRecovery);
    assert(rollover is None && recovery == Some(GateName::CapacityRecovery)); // checks preparation_gate_rule with rollout_slot_plan_client::exact_gate_and_capacity in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
    let regular = preparation_capacity(GateName::Segments);
    let small = preparation_capacity(GateName::CapacityRecovery);
    assert(regular == 2 && small == 1); // checks preparation_capacity_rule with rollout_slot_plan_client::exact_gate_and_capacity in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
}

pub fn slot_rows_and_request_are_exact() {
    let bytes: &[u8] = &[9u8; 32];
    let other: &[u8] = &[8u8; 32];
    let wrong = Fingerprint { kind: DigestKind::Generic, bytes: other };
    let digest = Fingerprint { kind: DigestKind::Generic, bytes };
    let slot = SlotFacts { holder: "holder", fingerprint: digest, fence: 2, expires_at: 7 };
    let rows: &[SlotFacts<'_>] = &[slot];
    proof {
        reveal_strlit("holder");
        assert("holder"@ =~= seq!['h', 'o', 'l', 'd', 'e', 'r']);
        assert(encode_utf8(seq!['h', 'o', 'l', 'd', 'e', 'r']).len() == 6) by (compute);
        assert(rows@.len() == 1 && rows@[0].fingerprint.bytes@.len() == 32);
        assert(rows@[0].fingerprint.bytes@[0] == 9 && wrong.bytes@[0] == 8);
    }
    let valid = stored_preparation_slots_valid(GateName::Segments, 2, rows);
    let invalid = stored_preparation_slots_valid(GateName::Segments, 1, rows);
    assert(valid && !invalid); // checks stored_preparation_slots_rule with rollout_slot_plan_client::slot_rows_and_request_are_exact in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
    let matches = slot_fingerprint_matches(&rows[0].fingerprint, &wrong);
    assert(!matches); // checks slot_fingerprint_rule with rollout_slot_plan_client::slot_rows_and_request_are_exact in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
    let observed = slot_observations(rows, "holder", &wrong);
    assert(observed@.len() == 1 && observed@[0].holder_matches && !observed@[0].fingerprint_matches && observed@[0].expires_at == 7); // checks slot_observation_rule with rollout_slot_plan_client::slot_rows_and_request_are_exact in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
}

pub fn expired_replacement_preserves_observed_time() {
    let digest = Fingerprint { kind: DigestKind::Generic, bytes: &[9u8] };
    let prior = SlotFacts { holder: "older", fingerprint: digest, fence: 2, expires_at: 7 };
    let request = Fingerprint { kind: DigestKind::Generic, bytes: &[9u8] };
    let rows: &[SlotFacts<'_>] = &[prior];
    proof {
        reveal_strlit("older");
        reveal_strlit("new");
        assert(rows@.len() == 1 && rows@[0].holder@ != "new"@ && rows@[0].expires_at == 7);
        assert(request.bytes@ =~= seq![9u8]);
    }
    let choice = prepare_claim(GateName::Segments, rows, "new", &request, 2, 8);
    proof {
        let observed = Seq::new(rows@.len(), |i: int|
            claim_slot_observation(rows@[i], "new", &request));
        assert(observed.len() == 1 && !observed[0].holder_matches && observed[0].expires_at == 7);
        assert forall |candidate: PreparationSlotClaim|
            #[trigger] preparation_slot_selection(observed, 8, 2, candidate)
            implies candidate == PreparationSlotClaim::ReplaceExpired(0) by {
            match candidate {
                PreparationSlotClaim::Reclaim(i) | PreparationSlotClaim::FingerprintConflict(i) => {
                    assert(i == 0);
                    assert(observed[0].holder_matches);
                },
                PreparationSlotClaim::ReplaceExpired(i) => { assert(i == 0); },
                PreparationSlotClaim::Append | PreparationSlotClaim::Busy => {
                    assert(observed[0].expires_at > 8);
                },
            }
        };
        assert(choice is Ok);
        assert(choice->Ok_0.rows@ =~= seq![ClaimRow::Issued]);
    }
    assert(choice matches Ok(next) && next.rows@ =~= seq![ClaimRow::Issued] && next.replaced_expiry == Some(7) && next.slot.holder@ == "new"@ && next.slot.fingerprint.kind is Generic && next.slot.fingerprint.bytes@ =~= seq![9u8] && next.slot.fence == 3 && next.slot.expires_at == 120_008); // checks preparation_claim_rule with rollout_slot_plan_client::expired_replacement_preserves_observed_time in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
}

pub fn permit_postimage_and_renewal_retain_authority(holder: String) {
    let fingerprint = Fingerprint { kind: DigestKind::Generic, bytes: &[9u8] };
    let requested = SlotFacts { holder: "holder", fingerprint, fence: 2, expires_at: 8 };
    let digest = Fingerprint { kind: DigestKind::Generic, bytes: &[9u8] };
    let wrong = bind_preparation_permit(GateName::CapacityRecovery, &requested, AdmissionKind::Activation, "holder", &digest);
    assert(wrong is Conflict); // checks preparation_permit_rule with rollout_slot_plan_client::permit_postimage_and_renewal_retain_authority in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
    let capped = SlotFacts { holder: "holder", fingerprint: digest, fence: 2, expires_at: 7 };
    let accepted = returned_slot_index(&[capped], &requested);
    assert(accepted == Some(0)); // checks returned_slot_index_rule with rollout_slot_plan_client::permit_postimage_and_renewal_retain_authority in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
    let value = 9u8;
    let ghost original = holder@;
    let renewed = renewed_preparation_slot(Slot { holder, fingerprint: &value, fence: 2, expires_at: 28 }, 100);
    assert(renewed matches Some(next) && next.holder@ == original && next.fence == 2 && next.expires_at == 120_100); // checks preparation_renewal_rule with rollout_slot_plan_client::permit_postimage_and_renewal_retain_authority in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
}

pub fn slot_write_preserves_driver_payload() {
    let driver = slot_write_driver(SlotWriteFailure::Driver(29u64));
    let encoding = slot_write_driver(SlotWriteFailure::<u64>::Encoding);
    assert(driver == Some(29) && encoding is None); // checks slot_write_driver_rule with rollout_slot_plan_client::slot_write_preserves_driver_payload in agent_log_strand_c::preparation_slot_custody_binds_actual_fields
}

}
