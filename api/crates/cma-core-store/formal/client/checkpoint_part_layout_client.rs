use cma_core_store::checkpoint_part_layout::{
    checkpoint_uses_parts, parse_checkpoint_part_size, part_size_decimal, part_size_digits,
};
use vstd::prelude::*;

verus! {

fn check_checkpoint_suffix_threshold(size: u64) {
    let starts_parts = checkpoint_uses_parts(size);
    let single = checkpoint_uses_parts(33_554_432);
    let multipart = checkpoint_uses_parts(33_554_433);
    assert(starts_parts == (size > 33_554_432) && !single && multipart); // checks checkpoint_uses_parts_rule with check_checkpoint_suffix_threshold in checkpoint_part_layout::checkpoint_suffix_threshold_is_strict
}

fn check_checkpoint_part_size(raw: &[u8], maximum: u64) {
    let size = parse_checkpoint_part_size(raw, maximum);
    let first = [51u8, 51, 53, 53, 52, 52, 51, 51];
    let below = [51u8, 51, 53, 53, 52, 52, 51, 50];
    let leading_zero = [48u8, 51, 51, 53, 53, 52, 52, 51, 51];
    assert(first@ =~= seq![51u8, 51, 53, 53, 52, 52, 51, 51]);
    assert(below@ =~= seq![51u8, 51, 53, 53, 52, 52, 51, 50]);
    assert(part_size_decimal(seq![51u8, 51, 53, 53, 52, 52, 51, 51]) == 33_554_433) by (compute);
    assert(part_size_decimal(seq![51u8, 51, 53, 53, 52, 52, 51, 50]) == 33_554_432) by (compute);
    assert forall |i: int| 0 <= i < first@.len() implies
        cma_core_store::checkpoint_part_layout::part_size_digit(#[trigger] first@[i]) by {};
    assert(part_size_digits(first@));
    let accepted = parse_checkpoint_part_size(&first, 33_554_433);
    let refused = parse_checkpoint_part_size(&below, 33_554_433);
    let noncanonical = parse_checkpoint_part_size(&leading_zero, 33_554_433);
    let ghost bounded = size is Some ==> 33_554_432 < size->Some_0 <= maximum;
    assert(accepted == Some(33_554_433) && refused.is_none() && noncanonical.is_none() && bounded); // checks checkpoint_part_size_rule with check_checkpoint_part_size in checkpoint_part_layout::checkpoint_part_suffix_requires_canonical_size
}

}
