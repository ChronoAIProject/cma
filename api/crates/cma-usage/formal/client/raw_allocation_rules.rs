use cma_usage::raw_allocation_rules::*;
use vstd::prelude::*;

verus! {

pub fn authority_keys_keep_their_exact_slots() {
    let id = raw_allocation_field("_id");
    let owner = raw_allocation_field("owner");
    let sandbox = raw_allocation_field("sandbox_id");
    let end = raw_allocation_field("ended_at");
    let metadata = raw_allocation_field("billing_delivered");
    proof {
        reveal_strlit("document_schema_version");
        reveal_strlit("record");
        reveal_strlit("_id");
        reveal_strlit("owner");
        reveal_strlit("sandbox_id");
        reveal_strlit("revision");
        reveal_strlit("started_at");
        reveal_strlit("ended_at");
        reveal_strlit("billing_delivered");
        assert(raw_allocation_field_name(2) == "_id"@);
        assert(raw_allocation_field_name(3) == "owner"@);
        assert(raw_allocation_field_name(4) == "sandbox_id"@);
        assert(raw_allocation_field_name(7) == "ended_at"@);
        assert forall |i: int| 0 <= i < 8 implies {
            let label = #[trigger] raw_allocation_field_name(i);
            &&& ((label == "_id"@) == (i == 2))
            &&& ((label == "owner"@) == (i == 3))
            &&& ((label == "sandbox_id"@) == (i == 4))
            &&& ((label == "ended_at"@) == (i == 7))
            &&& label != "billing_delivered"@
        } by {
            assert(i == 0 || i == 1 || i == 2 || i == 3 || i == 4 || i == 5 || i == 6 || i == 7);
        }
    }
    assert(id == Some(2usize) && owner == Some(3usize) && sandbox == Some(4usize) // checks raw_allocation_field_rule as raw_allocation_field with raw_allocation_rules::authority_keys_keep_their_exact_slots in raw_allocation_event_boundary::raw_event_refuses_duplicate_authority_and_wrongly_typed_coordinates
        && end == Some(7usize) && metadata.is_none());
}

pub fn an_occupied_slot_is_refused_and_an_empty_slot_keeps_the_observed_value() {
    let first = raw_allocation_insert(&None, 17u64);
    let duplicate = raw_allocation_insert(&Some(17u64), 18u64);
    let identical_duplicate = raw_allocation_insert(&Some(17u64), 17u64);
    assert(first == Some(17u64) && duplicate.is_none() && identical_duplicate.is_none()); // checks raw_allocation_insert_rule as raw_allocation_insert with raw_allocation_rules::an_occupied_slot_is_refused_and_an_empty_slot_keeps_the_observed_value in raw_allocation_event_boundary::raw_event_refuses_duplicate_authority_and_wrongly_typed_coordinates
}

pub fn a_present_schema_must_equal_the_required_value() {
    let exact = raw_allocation_schema(Some(1), 1);
    let old = raw_allocation_schema(Some(0), 1);
    let missing = raw_allocation_schema(None, 1);
    assert(exact && !old && !missing); // checks raw_allocation_schema_rule as raw_allocation_schema with raw_allocation_rules::a_present_schema_must_equal_the_required_value in raw_allocation_event_boundary::raw_event_preserves_the_schema_types_and_large_integer_coordinates
}

pub fn the_envelope_requires_each_original_value_and_exact_signed_integer_range() {
    let row = AllocationEventIdentity {
        id: "id", owner: "owner", sandbox: "sandbox",
        revision: 9_007_199_254_740_993, started_at: 100, ended_at: 400,
    };
    let envelope = RawAllocationIdentity {
        id: Some("id"), owner: Some("owner"), sandbox: Some("sandbox"),
        revision: Some(9_007_199_254_740_993), started_at: Some(100), ended_at: Some(400),
    };
    let wrong_owner = RawAllocationIdentity {
        id: Some("id"), owner: Some("different"), sandbox: Some("sandbox"),
        revision: Some(9_007_199_254_740_993), started_at: Some(100), ended_at: Some(400),
    };
    let oversized = AllocationEventIdentity {
        id: "id", owner: "owner", sandbox: "sandbox",
        revision: u64::MAX, started_at: 100, ended_at: 400,
    };
    proof {
        reveal_strlit("owner");
        reveal_strlit("different");
    }
    let exact = raw_allocation_identity(&row, &envelope);
    let other = raw_allocation_identity(&row, &wrong_owner);
    let overflow = raw_allocation_identity(&oversized, &envelope);
    assert(exact && !other && !overflow); // checks raw_allocation_identity_rule as raw_allocation_identity with raw_allocation_rules::the_envelope_requires_each_original_value_and_exact_signed_integer_range in raw_allocation_event_boundary::raw_event_validates_unrecognized_nested_bson_and_the_event_identity
}

}
