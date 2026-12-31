use cma_usage::allocated_transport_rules::*;
use cma_usage::usage_outbox_rules::{decimal_digits, decimal_prefix, outbox_decimal_rule};
use vstd::utf8::encode_utf8;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn example_wire_bytes() -> Seq<u8> {
    seq![b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'4', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0']
}

proof fn literal_id_coordinates(wire_id: &str)
    requires wire_id.spec_bytes() == example_wire_bytes(),
    ensures
        wire_id.spec_bytes().len() == 36,
        forall |i: int| 0 <= i < 36 ==>
            #[trigger] allocated_wire_uuid_byte(i, wire_id.spec_bytes()[i]),
{
    let bytes = example_wire_bytes();
    assert forall |i: int| 0 <= i < 36 implies #[trigger] allocated_wire_uuid_byte(i, wire_id.spec_bytes()[i]) by {
        assert(bytes[i] == if i == 8 || i == 13 || i == 18 || i == 23 { b'-' } else if i == 14 { b'4' } else { b'0' });
    }
}

proof fn one_digit(bytes: Seq<u8>, digit: u8, value: u64)
    requires bytes == seq![digit], b'0' <= digit <= b'9', value as int == digit as int - b'0' as int,
    ensures outbox_decimal_rule(bytes, Some(value)),
{
    assert(decimal_prefix(Seq::<u8>::empty()) == 0) by (compute);
    assert(bytes.drop_last() =~= Seq::<u8>::empty());
    reveal_with_fuel(decimal_prefix, 2);
    assert(decimal_prefix(bytes) == value);
    assert forall |offset: int| 0 <= offset <= 1
        implies #[trigger] decimal_prefix(bytes.take(offset)) <= i64::MAX by {
        if offset == 0 {
            assert(bytes.take(offset) =~= Seq::<u8>::empty());
        } else {
            assert(offset == 1);
            assert(bytes.take(offset) =~= bytes);
        }
    }
    assert(decimal_digits(bytes, 1));
}

proof fn numeric_literals()
    ensures
        "0".spec_bytes() == seq![b'0'], "1".spec_bytes() == seq![b'1'],
        "".spec_bytes() == Seq::<u8>::empty(),
        decimal_prefix("0".spec_bytes()) == 0, decimal_prefix("1".spec_bytes()) == 1,
        outbox_decimal_rule("0".spec_bytes(), Some(0)),
        !outbox_decimal_rule("0".spec_bytes(), None),
        outbox_decimal_rule("1".spec_bytes(), Some(1)),
        !outbox_decimal_rule("1".spec_bytes(), None),
        outbox_decimal_rule("".spec_bytes(), None),
{
    reveal_strlit("0"); reveal_strlit("1"); reveal_strlit("");
    assert("0"@ =~= seq!['0']);
    assert("1"@ =~= seq!['1']);
    assert(""@ =~= Seq::<char>::empty());
    reveal_with_fuel(encode_utf8, 2);
    reveal(vstd::utf8::encode_scalar);
    assert('0' as u32 == 48);
    assert('1' as u32 == 49);
    assert(48u32 & 127u32 == 48u32) by (bit_vector);
    assert(49u32 & 127u32 == 49u32) by (bit_vector);
    assert(encode_utf8(seq!['0']) =~= seq![b'0']);
    assert(encode_utf8(seq!['1']) =~= seq![b'1']);
    assert(encode_utf8(Seq::<char>::empty()) =~= Seq::<u8>::empty());
    one_digit("0".spec_bytes(), b'0', 0);
    one_digit("1".spec_bytes(), b'1', 1);
}

pub fn uuid_keeps_legacy_variant_and_requires_lowercase(wire_id: &str)
    requires wire_id.spec_bytes() == example_wire_bytes(),
{
    proof { literal_id_coordinates(wire_id); numeric_literals(); }
    let good = allocated_wire_id(wire_id);
    let bad = allocated_wire_id("");
    assert(good && !bad); // checks allocated_wire_id_rule as allocated_wire_id with allocated_transport_rules::uuid_keeps_legacy_variant_and_requires_lowercase in allocated_transport::checks_wire_receipt_and_cursor
}

pub fn receipt_clock_uses_exact_slack_and_saturation() {
    let ordinary = receipt_latest(4);
    let saturated = receipt_latest(u128::MAX - 1);
    assert(ordinary == 30004 && saturated == u128::MAX); // checks receipt_latest_rule as receipt_latest with allocated_transport_rules::receipt_clock_uses_exact_slack_and_saturation in allocated_transport::checks_wire_receipt_and_cursor
}

pub fn malformed_accepted_at_precedes_receipt_identity(wire_id: &str)
    requires wire_id.spec_bytes() == example_wire_bytes(),
{
    proof { literal_id_coordinates(wire_id); numeric_literals(); }
    let event = ReceiptEvent { event_id: "event", stream_id: "stream", sequence: 0, digest: "digest", produced_at: 0 };
    let correct = ReceiptFields { receipt_id: wire_id, event_id: "event", stream_id: "stream", sequence: "0", digest: "digest", accepted_at: "0" };
    let malformed = ReceiptFields { accepted_at: "", receipt_id: "", ..correct };
    let valid = allocated_receipt_admission(&correct, &event);
    let invalid = allocated_receipt_admission(&malformed, &event);
    assert(valid == Ok(0) && invalid == Err(TransportError::Invalid)); // checks allocated_receipt_admission_rule as allocated_receipt_admission with allocated_transport_rules::malformed_accepted_at_precedes_receipt_identity in allocated_transport::checks_wire_receipt_and_cursor
}

pub fn binding_preserves_digests_and_sequence_errors() {
    proof { numeric_literals(); reveal_strlit("digest"); reveal_strlit("wrong"); }
    let event = ReceiptEvent { event_id: "event", stream_id: "stream", sequence: 0, digest: "digest", produced_at: 1 };
    let retained = ReceiptFields { receipt_id: "", event_id: "event", stream_id: "stream", sequence: "0", digest: "digest", accepted_at: "0" };
    let wrong = ReceiptFields { digest: "wrong", ..retained };
    let malformed = ReceiptFields { sequence: "", ..retained };
    let good = allocated_receipt_binding(&retained, &event, 2, 2);
    let conflict = allocated_receipt_binding(&wrong, &event, 2, 2);
    let invalid = allocated_receipt_binding(&malformed, &event, 0, 0);
    assert(good is Ok && conflict == Err(TransportError::Conflict) && invalid == Err(TransportError::Invalid)); // checks allocated_receipt_binding_rule as allocated_receipt_binding with allocated_transport_rules::binding_preserves_digests_and_sequence_errors in allocated_transport::checks_wire_receipt_and_cursor
}

pub fn receipt_requires_an_exact_identity_and_expires_at_the_original_boundary(wire_id: &str)
    requires wire_id.spec_bytes() == example_wire_bytes(),
{
    proof { literal_id_coordinates(wire_id); numeric_literals(); }
    let event = ReceiptEvent { event_id: "event", stream_id: "stream", sequence: 0, digest: "digest", produced_at: 0 };
    let receipt = ReceiptFields { receipt_id: wire_id, event_id: "event", stream_id: "stream", sequence: "0", digest: "digest", accepted_at: "0" };
    let malformed = ReceiptFields { accepted_at: "", ..receipt };
    let good = allocated_receipt_decision(&receipt, &event, 0);
    let invalid = allocated_receipt_decision(&malformed, &event, 0);
    assert(good is Ok && invalid == Err(TransportError::Invalid)); // checks allocated_receipt_decision_rule as allocated_receipt_decision with allocated_transport_rules::receipt_requires_an_exact_identity_and_expires_at_the_original_boundary in allocated_transport::checks_wire_receipt_and_cursor
}

pub fn a_zero_cursor_has_no_digest() {
    let empty = allocated_cursor_head(0, None);
    let missing = allocated_cursor_head(1, None);
    assert(empty && !missing); // checks allocated_cursor_head_rule as allocated_cursor_head with allocated_transport_rules::a_zero_cursor_has_no_digest in allocated_transport::checks_wire_receipt_and_cursor
}

pub fn the_header_keeps_zero_bounds_and_refuses_excess_ranges(wire_id: &str)
    requires wire_id.spec_bytes() == example_wire_bytes(),
{
    proof { literal_id_coordinates(wire_id); numeric_literals(); }
    let cursor = AllocatedCursorHeader { stream: wire_id, contiguous: "0", validated: "0", highest: "0", head: None, validated_head: None, missing_count: 512 };
    let excess = AllocatedCursorHeader { missing_count: 513, ..cursor };
    let admitted = allocated_cursor_header(&cursor, wire_id);
    let rejected = allocated_cursor_header(&excess, wire_id);
    assert((admitted matches Some(bounds) && bounds.contiguous == 0 && bounds.validated == 0 && bounds.highest == 0) && rejected.is_none()); // checks allocated_cursor_header_rule as allocated_cursor_header with allocated_transport_rules::the_header_keeps_zero_bounds_and_refuses_excess_ranges in allocated_transport::checks_wire_receipt_and_cursor
}

pub fn missing_ranges_are_strictly_after_the_previous_end(one: &[MissingRange], overlap: &[MissingRange])
    requires
        one@.len() == 1, overlap@.len() == 1,
        one@[0].from@ == "1"@, one@[0].through@ == "1"@,
        overlap@[0].from@ == "0"@, overlap@[0].through@ == "1"@,
{
    proof {
        numeric_literals();
        assert(allocated_raw_range_at(0, 1, one@, 0));
        assert(!allocated_raw_range_at(0, 1, overlap@, 0));
        assert forall |i: int| 0 <= i < one@.len() implies #[trigger] allocated_raw_range_at(0, 1, one@, i) by {
            assert(i == 0);
        }
    }
    let first = allocated_cursor_ranges(0, 1, one);
    let rejected = allocated_cursor_ranges(0, 1, overlap);
    assert(first && !rejected); // checks allocated_cursor_ranges_rule as allocated_cursor_ranges with allocated_transport_rules::missing_ranges_are_strictly_after_the_previous_end in allocated_transport::checks_wire_receipt_and_cursor
}

pub fn full_cursor_returns_the_contiguous_coordinate(correct: &Cursor, malformed: &Cursor, wire_id: &str)
    requires
        wire_id.spec_bytes() == example_wire_bytes(),
        correct.stream_id@ == wire_id@,
        correct.contiguous_sequence@ == "0"@,
        correct.validated_sequence@ == "0"@,
        correct.highest_sequence@ == "0"@,
        correct.head_digest.is_none(),
        correct.validated_head_digest.is_none(),
        correct.missing_ranges@.len() == 0,
        malformed.contiguous_sequence@ == ""@,
{
    proof { literal_id_coordinates(wire_id); numeric_literals(); }
    let accepted = correct.validate(wire_id);
    let refused = malformed.validate(wire_id);
    assert(accepted == Ok(0) && refused == Err(TransportError::Invalid)); // checks allocated_cursor_rule as allocated_cursor with allocated_transport_rules::full_cursor_returns_the_contiguous_coordinate in allocated_transport::checks_wire_receipt_and_cursor
}

pub fn the_wire_refuses_missing_digits() {
    proof { numeric_literals(); }
    let zero = allocated_wire_integer("0");
    let invalid = allocated_wire_integer("");
    assert(zero == Ok(0) && invalid == Err(TransportError::Invalid)); // checks allocated_wire_integer_rule as allocated_wire_integer with allocated_transport_rules::the_wire_refuses_missing_digits in allocated_transport::checks_wire_receipt_and_cursor
}

}
