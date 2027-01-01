use cma_sandbox_domain::answer_context::{answer_context_coordinates_valid, parse_answer_sequence};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_answer_context_coordinates(turn: u64, answer: u64) {
    let allowed = answer_context_coordinates_valid(turn, answer);
    assert(allowed ==> 0 < turn < answer);
    let highest = i64::MAX as u64;
    let accepted = answer_context_coordinates_valid(highest - 1, highest);
    let too_high = answer_context_coordinates_valid(highest - 1, highest + 1);
    let equal = answer_context_coordinates_valid(1, 1);
    let zero = answer_context_coordinates_valid(0, 1);
    assert(accepted && !too_high && !equal && !zero); // checks answer_context_coordinates_rule with answer_context_client::check_answer_context_coordinates in title_log_projection::answer_context_requires_order_and_signed_storage_bounds
}

pub fn check_answer_sequence_decimal() {
    let canonical = "12";
    let padded = "012";
    let decoded = parse_answer_sequence(canonical);
    let refused = parse_answer_sequence(padded);
    proof {
        reveal_strlit("12");
        reveal_strlit("012");
        vstd::string::is_ascii_spec_bytes(canonical);
        vstd::string::is_ascii_spec_bytes(padded);
        assert(canonical.spec_bytes() =~= seq![b'1', b'2']);
        assert(padded.spec_bytes() =~= seq![b'0', b'1', b'2']);
        reveal_with_fuel(cma_sandbox_domain::answer_context::answer_decimal_value, 4);
    }
    assert(decoded == Some(12) && refused is None); // checks answer_sequence_decimal_rule with answer_context_client::check_answer_sequence_decimal in title_log_projection::stored_answer_sequence_preserves_canonical_unsigned_decimal
}

}
