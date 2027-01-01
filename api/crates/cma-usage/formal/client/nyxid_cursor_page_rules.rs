use cma_usage::allocated_transport_rules::TransportError;
use cma_usage::nyxid_cursor_page_rules::*;
use cma_usage::usage_outbox_rules::{decimal_digits, decimal_prefix, outbox_decimal_rule};
use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;
use vstd::prelude::*;

verus! {

pub fn all_pages_need_the_matching_validated_head_and_a_bounded_token() {
    let initial = nyxid_cursor_page(0, None, None);
    let continuation = nyxid_cursor_page(7, Some("retained"), Some(4096));
    let zero_head = nyxid_cursor_page(0, Some("retained"), None);
    let missing_head = nyxid_cursor_page(7, None, None);
    let empty = nyxid_cursor_page(7, Some("retained"), Some(0));
    let oversized = nyxid_cursor_page(7, Some("retained"), Some(4097));
    assert(initial && continuation && !zero_head && !missing_head && !empty && !oversized); // checks nyxid_cursor_page_rule as nyxid_cursor_page with nyxid_cursor_page_rules::all_pages_need_the_matching_validated_head_and_a_bounded_token in nyxid_cursor_page_rules::all_pages_need_the_matching_validated_head_and_a_bounded_token
}


proof fn initial_sequence_and_empty_literal()
    ensures
        "0".spec_bytes() == seq![b'0'],
        decimal_prefix("0".spec_bytes()) == 0,
        !outbox_decimal_rule("0".spec_bytes(), None),
        "".spec_bytes() == Seq::<u8>::empty(),
{
    reveal_strlit("0");
    reveal_strlit("");
    assert("0"@ =~= seq!['0']);
    assert(""@ =~= Seq::<char>::empty());
    reveal_with_fuel(encode_utf8, 2);
    reveal(vstd::utf8::encode_scalar);
    assert('0' as u32 == 48);
    assert(48u32 & 127u32 == 48u32) by (bit_vector);
    assert("0".spec_bytes() =~= seq![b'0']);
    let bytes = "0".spec_bytes();
    assert(bytes.drop_last() =~= Seq::<u8>::empty());
    reveal_with_fuel(decimal_prefix, 2);
    assert(decimal_prefix(bytes) == 0);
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
    assert(outbox_decimal_rule(bytes, Some(0)));
}

pub fn only_canonical_sequence_with_matching_head_and_page_is_accepted() {
    proof { initial_sequence_and_empty_literal(); }
    let initial = nyxid_page_input("0", None, None);
    let stray_head = nyxid_page_input("0", Some("unbound"), None);
    let empty_token = nyxid_page_input("0", None, Some(""));
    let empty_sequence = nyxid_page_input("", None, None);
    assert(initial == Ok(()) && stray_head == Err(TransportError::Invalid) // checks nyxid_page_input_rule as nyxid_page_input with nyxid_cursor_page_rules::only_canonical_sequence_with_matching_head_and_page_is_accepted in nyxid_cursor_page_rules::only_canonical_sequence_with_matching_head_and_page_is_accepted
        && empty_token == Err(TransportError::Invalid)
        && empty_sequence == Err(TransportError::Invalid));
}

pub fn decoding_keeps_the_value_and_maps_every_parse_error() {
    let decoded = nyxid_decode::<u64, u8>(Ok(42));
    let malformed = nyxid_decode::<u64, u8>(Err(17));
    assert(decoded == Ok(42) && malformed == Err(TransportError::Invalid)); // checks nyxid_decode_rule as nyxid_decode with nyxid_cursor_page_rules::decoding_keeps_the_value_and_maps_every_parse_error in nyxid_cursor_page_rules::decoding_keeps_the_value_and_maps_every_parse_error
}

pub fn ordered_endpoints_are_carried_unchanged(first: String, last: String) {
    let ghost from = first@;
    let ghost through = last@;
    let range = nyxid_missing_range(first, last);
    assert(range.from@ == from && range.through@ == through); // checks nyxid_missing_range_rule as nyxid_missing_range with nyxid_cursor_page_rules::ordered_endpoints_are_carried_unchanged in nyxid_cursor_page_rules::ordered_endpoints_are_carried_unchanged
}

}
