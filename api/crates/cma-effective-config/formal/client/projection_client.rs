use cma_effective_config::checked_projection as projection;

verus! {

pub fn check_f32(bits: u32) {
    let finite = projection::finite_f32(bits);
    let ghost nonfinite = 0x7f80_0000 <= bits <= 0x7fff_ffff || bits >= 0xff80_0000;
    assert(!finite == nonfinite); // checks float32_rule as projection_f32 with check_f32 in projection::finite_floats_preserve_every_bit_and_refuse_both_infinities_and_nans
}

proof fn float32_examples() {
    assert(projection::float32_rule(0x7f7f_ffff, true));
    assert(projection::float32_rule(0x7f80_0000, false));
    assert(projection::float32_rule(0x7f80_0001, false));
    assert(projection::float32_rule(0x8000_0000, true));
    assert(projection::float32_rule(0xff7f_ffff, true));
    assert(projection::float32_rule(0xff80_0000, false));
    assert(projection::float32_rule(0xffff_ffff, false));
}

pub fn check_f64(bits: u64) {
    let finite = projection::finite_f64(bits);
    let ghost nonfinite = 0x7ff0_0000_0000_0000 <= bits <= 0x7fff_ffff_ffff_ffff
        || bits >= 0xfff0_0000_0000_0000;
    assert(!finite == nonfinite); // checks float64_rule as projection_f64 with check_f64 in projection::finite_floats_preserve_every_bit_and_refuse_both_infinities_and_nans
}

proof fn float64_examples() {
    assert(projection::float64_rule(0x7fef_ffff_ffff_ffff, true));
    assert(projection::float64_rule(0x7ff0_0000_0000_0000, false));
    assert(projection::float64_rule(0x7ff0_0000_0000_0001, false));
    assert(projection::float64_rule(0x8000_0000_0000_0000, true));
    assert(projection::float64_rule(0xffef_ffff_ffff_ffff, true));
    assert(projection::float64_rule(0xfff0_0000_0000_0000, false));
    assert(projection::float64_rule(0xffff_ffff_ffff_ffff, false));
}

pub fn check_origin_bytes(bytes: &[u8]) {
    let accepted = projection::valid_origin_bytes(bytes);
    let ghost input = bytes@;
    let ghost forbidden = exists |i: int| 0 <= i < input.len()
        && (#[trigger] input[i] <= b' ' || input[i] >= 127
            || matches!(input.index(i), b'@' | b'?' | b'#' | b'%' | b'\\' | b'"'));
    assert(!accepted == (input.len() > 255 || forbidden)); // checks origin_bytes_rule as projection_origin_bytes with check_origin_bytes in projection::origins_keep_their_original_text_and_both_length_bounds
}

proof fn origin_byte_examples() {
    assert(projection::origin_byte(b'!'));
    assert(!projection::origin_byte(b' '));
    assert(projection::origin_byte(b'~'));
    assert(!projection::origin_byte(127));
    assert(!projection::origin_byte(b'@'));
    assert(!projection::origin_byte(b'?'));
    assert(!projection::origin_byte(b'#'));
    assert(!projection::origin_byte(b'%'));
    assert(!projection::origin_byte(b'\\'));
    assert(!projection::origin_byte(b'"'));
    let maximum = Seq::new(255, |_: int| b'x');
    assert(projection::origin_bytes_rule(maximum, true));
    assert(projection::origin_bytes_rule(maximum.push(b'x'), false));
}

pub fn check_origin_count(count: usize) {
    let accepted = projection::origin_count_allowed(count);
    assert(!accepted == (count > 8)); // checks origin_count_rule as projection_origin_count with check_origin_count in projection::origin_lists_keep_order_and_refuse_the_whole_invalid_list
}

proof fn origin_list_examples() {
    assert(projection::origin_count_rule(0, true));
    assert(projection::origin_count_rule(8, true));
    assert(projection::origin_count_rule(9, false));
}

pub fn check_parsed_origin(
    scheme: bool,
    host: bool,
    clean_authority: bool,
    clean_suffix: bool,
    root_path: bool,
    length: usize,
) {
    let accepted = projection::parsed_origin_allowed(
        scheme, host, clean_authority, clean_suffix, root_path, length,
    );
    assert(accepted == (length < 256 && scheme && host && clean_authority && clean_suffix && root_path)); // checks parsed_origin_rule as projection_parsed_origin with check_parsed_origin in projection::origins_keep_their_original_text_and_both_length_bounds
}

proof fn parsed_examples() {
    assert(projection::parsed_origin_rule(true, true, true, true, true, 255, true));
    assert(projection::parsed_origin_rule(true, true, true, true, true, 256, false));
    assert(projection::parsed_origin_rule(false, true, true, true, true, 255, false));
    assert(projection::parsed_origin_rule(true, false, true, true, true, 255, false));
    assert(projection::parsed_origin_rule(true, true, false, true, true, 255, false));
    assert(projection::parsed_origin_rule(true, true, true, false, true, 255, false));
    assert(projection::parsed_origin_rule(true, true, true, true, false, 255, false));
}

}

verus! {

pub fn check_number(number: projection::Number) {
    let result = projection::accepted_number(number);
    let ghost refused = match number {
        projection::Number::Float32(bits) => (0x7f80_0000 <= bits <= 0x7fff_ffff)
            || bits >= 0xff80_0000,
        projection::Number::Float64(bits) => (0x7ff0_0000_0000_0000 <= bits <= 0x7fff_ffff_ffff_ffff)
            || bits >= 0xfff0_0000_0000_0000,
        _ => false,
    };
    assert(result == if refused { None } else { Some(number) }); // checks number_rule as projection_number with check_number in projection::numeric_and_optional_projections_keep_their_full_payloads
}

proof fn number_examples() {
    let min = projection::Number::Signed(i64::MIN);
    let max = projection::Number::Unsigned(u64::MAX);
    let nanos = projection::Number::Nanoseconds(u128::MAX);
    assert(projection::number_rule(min, Some(min)));
    assert(projection::number_rule(max, Some(max)));
    assert(projection::number_rule(nanos, Some(nanos)));
    assert(projection::number_rule(projection::Number::Float32(0x7f80_0000), None));
    assert(projection::number_rule(projection::Number::Float64(0xfff0_0000_0000_0000), None));
}

pub fn check_optional(input: Option<u8>, null: u8, succeeds: bool) {
    let project = |value: u8| -> (result: Option<u8>)
        requires input == Some(value),
        ensures result == if succeeds { Some(value) } else { None },
    {
        if succeeds { Some(value) } else { None }
    };
    let result = projection::project_optional(input, null, project);
    let ghost expected = match (input, succeeds) {
        (None, _) => Some(null),
        (Some(value), true) => Some(value),
        (Some(_), false) => None,
    };
    assert(result == expected); // checks optional_rule as projection_optional with check_optional in projection::numeric_and_optional_projections_keep_their_full_payloads
}

pub fn check_authority(bytes: &[u8]) {
    let accepted = projection::valid_origin_authority(bytes);
    let ghost input = bytes@;
    let ghost misplaced = exists |i: int| 0 <= i < input.len()
        && #[trigger] input[i] == b'/' && (i == 0 || i + 1 != input.len());
    assert(!accepted == (input.len() == 0 || misplaced)); // checks origin_authority_rule as projection_authority with check_authority in projection::origins_keep_their_original_text_and_both_length_bounds
}

proof fn authority_examples() {
    assert(projection::origin_authority_rule(Seq::<u8>::empty(), false));
    assert(projection::origin_authority_rule(seq![b'/'], false));
    assert(projection::origin_authority_rule(seq![b'x'], true));
    assert(projection::origin_authority_rule(seq![b'x', b'/'], true));
    assert(projection::origin_authority_rule(seq![b'x', b'/', b'/'], false));
    assert(projection::origin_authority_rule(seq![b'x', b'/', b'.'], false));
}

pub fn check_accepted_origin_retains_the_input_spelling() {
    let parsed = projection::ParsedOrigin {
        scheme: "http", host_present: true, username: "", password_present: false,
        query_present: false, fragment_present: false, path: "/", normalized_len: 255,
    };
    proof { reveal_strlit(""); }
    let accepted = projection::retain_origin("HTTP://EXAMPLE.TEST:80/", parsed);
    let credentials = projection::ParsedOrigin {
        scheme: "https", host_present: true, username: "", password_present: true,
        query_present: false, fragment_present: false, path: "/", normalized_len: 12,
    };
    let refused = projection::retain_origin("https://example.test", credentials);
    assert((accepted matches Some(original) && original@ == "HTTP://EXAMPLE.TEST:80/"@) && refused.is_none()); // checks accepted_origin_rule as origin_original_identity with check_accepted_origin_retains_the_input_spelling in projection::origins_keep_their_original_text_and_both_length_bounds
}

pub fn check_origin_list_preserves_order_and_refuses_missing_entries() {
    let parse = |input: &u64| -> (result: Option<u64>)
        ensures result == if *input == 0 { None } else { Some(*input) }
    { if *input == 0 { None } else { Some(*input) } };
    let valid: &[u64] = &[9, 4];
    let invalid: &[u64] = &[9, 0, 4];
    let overlong: &[u64] = &[9; 9];
    let accepted = projection::project_origin_list(valid, parse);
    let refused = projection::project_origin_list(invalid, parse);
    let too_long = projection::project_origin_list(overlong, parse);
    proof {
        assert(valid@ =~= seq![9u64, 4u64]);
        assert(invalid@ =~= seq![9u64, 0u64, 4u64]);
        assert forall |i: int| 0 <= i < valid@.len() implies
            !#[trigger] parse.ensures((&valid@[i],), None) by {
            assert(i == 0 || i == 1);
        }
        if accepted is Some {
            let values = accepted->Some_0@;
            assert(parse.ensures((&valid@[0],), Some(values[0])));
            assert(parse.ensures((&valid@[1],), Some(values[1])));
            assert(values =~= seq![9u64, 4u64]);
        }
        if refused is Some {
            let values = refused->Some_0@;
            assert(parse.ensures((&invalid@[1],), Some(values[1])));
        }
    }
    assert((accepted matches Some(values) && values@ =~= seq![9u64, 4u64]) && refused.is_none() && too_long.is_none()); // checks origin_list_rule as origin_ordered_list with check_origin_list_preserves_order_and_refuses_missing_entries in projection::origin_lists_keep_order_and_refuse_the_whole_invalid_list
}

}
