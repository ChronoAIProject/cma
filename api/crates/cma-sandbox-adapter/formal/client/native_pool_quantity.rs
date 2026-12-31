use cma_sandbox_adapter::pool_quantity::{
    omitted_false_defaults, quantity_field, quantity_prefix_end, quantity_scale,
    within_quantity_tolerance,
};
use vstd::prelude::*;

verus! {

pub fn fields_with_resource_quantity_semantics() {
    let cpu = quantity_field(Some("cpu"));
    let memory = quantity_field(Some("memory"));
    let storage = quantity_field(Some("storage"));
    let identity = quantity_field(Some("image"));
    let absent = quantity_field(None);
    assert(cpu && memory && storage && !identity && !absent); // checks quantity_field_rule with native_pool_quantity::fields_with_resource_quantity_semantics in native_pool_quantity::pool_quantity_admits_only_the_named_default_fields
}

pub fn only_known_false_defaults_may_be_missing() {
    let host = omitted_false_defaults("hostNetwork");
    let readonly = omitted_false_defaults("readOnly");
    let image = omitted_false_defaults("image");
    assert(host && readonly && !image); // checks omitted_false_rule with native_pool_quantity::only_known_false_defaults_may_be_missing in native_pool_quantity::pool_quantity_admits_only_the_named_default_fields
}

pub fn ordered_difference_may_equal_the_tolerance() {
    let bound = 0x3ff0_0000_0000_0000u64;
    let equal = within_quantity_tolerance(bound, bound);
    let above = within_quantity_tolerance(bound + 1, bound);
    let nan = within_quantity_tolerance(0x7ff8_0000_0000_0000u64, 0x7ff8_0000_0000_0000u64);
    assert(equal && !above && !nan); // checks quantity_tolerance_rule with native_pool_quantity::ordered_difference_may_equal_the_tolerance in native_pool_quantity::pool_quantity_comparison_preserves_the_original_tolerance
}

pub fn prefix_stops_at_the_first_suffix_byte() {
    let input: [u8; 4] = [b'-', b'.', b'1', b'm'];
    let end = quantity_prefix_end(&input);
    assert(end == 3); // checks quantity_prefix_rule with native_pool_quantity::prefix_stops_at_the_first_suffix_byte in native_pool_quantity::pool_quantity_uses_exact_prefix_and_scales
}

pub fn decimal_and_binary_units_are_distinct() {
    let milli = quantity_scale("m");
    let mebi = quantity_scale("Mi");
    let typo = quantity_scale("mi");
    assert(milli == Some((1u64, 1_000u64)) && mebi == Some((1_048_576u64, 1u64)) && typo.is_none()); // checks quantity_scale_rule with native_pool_quantity::decimal_and_binary_units_are_distinct in native_pool_quantity::pool_quantity_uses_exact_prefix_and_scales
}

}
