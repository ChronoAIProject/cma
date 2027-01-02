use cma_usage::allocated_payload_rules::*;
use std::cmp::Ordering;
use vstd::prelude::*;

verus! {

pub fn payload_millis_stays_in_the_signed_range() {
    let last = payload_millis(9_223_372_036_854_775);
    let refused = payload_millis(9_223_372_036_854_776);
    assert(last == Some(9_223_372_036_854_775_000) && refused.is_none()); // checks payload_millis_rule as payload_millis with allocated_payload_rules::payload_millis_stays_in_the_signed_range in allocated_payload::keeps_the_billing_wire_limits
}

pub fn payload_requires_the_cutoff_and_a_signed_successor() {
    let last = payload_sequence(i64::MAX as u64 - 1, 10, 10);
    let early = payload_sequence(0, 10, 9);
    let exhausted = payload_sequence(i64::MAX as u64, 10, 10);
    assert(last == Some(i64::MAX as u64) && early.is_none() && exhausted.is_none()); // checks payload_sequence_rule as payload_sequence with allocated_payload_rules::payload_requires_the_cutoff_and_a_signed_successor in allocated_payload::keeps_the_billing_wire_limits
}

pub fn payload_gap_has_the_original_endpoints() {
    let gap = payload_missing_range(11, 17);
    let none = payload_missing_range(17, 17);
    assert(gap == Some((11, 17)) && none.is_none()); // checks payload_missing_range_rule as payload_missing_range with allocated_payload_rules::payload_gap_has_the_original_endpoints in allocated_payload::keeps_the_billing_wire_limits
}

pub fn payload_only_pairs_existing_fact_ids() {
    let fewer_ids = payload_fact_count(4, 2);
    let fewer_facts = payload_fact_count(2, 4);
    assert(fewer_ids == 2 && fewer_facts == 2); // checks payload_fact_count_rule as payload_fact_count with allocated_payload_rules::payload_only_pairs_existing_fact_ids in allocated_payload::keeps_the_billing_wire_limits
}

pub fn payload_uses_both_original_key_sources() {
    let keys = payload_id_inputs("stream", "epoch", 3, "transaction", 9);
    assert(keys.opening == ("stream", "epoch", 3) && keys.usage == ("stream", "transaction", 9)); // checks payload_id_inputs_rule as payload_id_inputs with allocated_payload_rules::payload_uses_both_original_key_sources in allocated_payload::keeps_the_billing_wire_limits
}

pub fn payload_sorts_on_the_actual_fact_id() {
    let left = [b'a', b'1'];
    let right = [b'a', b'2'];
    proof {
        assert(left@ =~= seq![97u8, 49u8]);
        assert(right@ =~= seq![97u8, 50u8]);
        assert forall |i: int| !#[trigger] payload_before_at(right@, left@, i) by {
            if 0 <= i < left@.len() {
                assert(i == 0 || i == 1);
            }
        };
    }
    let ordered = payload_fact_order(&left, &right);
    assert(ordered is Less); // checks payload_fact_order_rule as payload_fact_order with allocated_payload_rules::payload_sorts_on_the_actual_fact_id in allocated_payload::keeps_the_billing_wire_limits
}

pub fn payload_does_not_invent_missing_bindings() {
    let fields = PayloadResourceFields {
        runtime_id: Some("runtime"), runtime_generation: None,
        home_id: Some("home"), home_generation: Some("generation"),
    };
    let refused = payload_bindings(true, 1, &fields);
    let stopped = payload_bindings(false, 1, &fields);
    assert(refused.is_none() && (stopped matches Some(bindings) && bindings.runtime.is_none() && bindings.home == Some(("home", "generation")))); // checks payload_bindings_rule as payload_bindings with allocated_payload_rules::payload_does_not_invent_missing_bindings in allocated_payload::keeps_the_billing_wire_limits
}

#[verifier::bit_vector]
proof fn known_uuid_values(zero: u128, ones: u128)
    requires
        (zero >> 76) & 15u128 == 4u128,
        (ones >> 76) & 15u128 == 4u128,
        (zero >> 62) & 3u128 == 2u128,
        (ones >> 62) & 3u128 == 2u128,
        (zero ^ 0u128) & !((15u128 << 76) | (3u128 << 62)) == 0,
        (ones ^ u128::MAX) & !((15u128 << 76) | (3u128 << 62)) == 0,
    ensures
        zero == 0x00000000000040008000000000000000u128,
        ones == 0xffffffffffff4fffbfffffffffffffffu128,
{}

pub fn billing_uuid_preserves_the_non_tag_bits() {
    let zero = billing_uuid_value(0);
    let ones = billing_uuid_value(u128::MAX);
    assert((zero >> 76) & 15u128 == 4u128 && (ones >> 76) & 15u128 == 4u128); // checks billing_uuid_value_rule as billing_uuid_value with allocated_payload_rules::billing_uuid_preserves_the_non_tag_bits in allocated_payload::keeps_the_billing_wire_limits
    proof { known_uuid_values(zero, ones); }
    assert(zero == 0x00000000000040008000000000000000u128);
    assert(ones == 0xffffffffffff4fffbfffffffffffffffu128);
}

}
