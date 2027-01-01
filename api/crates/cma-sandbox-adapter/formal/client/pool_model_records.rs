use cma_sandbox_adapter::pool_model_records_policy::{
    pool_generation_is_zero, pool_logical_shape_matches,
};
use vstd::prelude::*;

verus! {

pub fn historical_generation_is_omitted_only_at_zero() {
    let zero = pool_generation_is_zero(&0);
    let first = pool_generation_is_zero(&1);
    let last = pool_generation_is_zero(&u64::MAX);
    assert(zero && !first && !last); // checks pool_generation_zero_rule with pool_model_records::historical_generation_is_omitted_only_at_zero in pool_management_plan::retained_record_fields_and_generation_keep_the_original_shape
}

pub fn pool_shape_requires_every_original_coordinate() {
    let original = (false, 100, 200);
    let exact = pool_logical_shape_matches(original, original, true, true);
    let canary = pool_logical_shape_matches(original, (true, 100, 200), true, true);
    let cpu = pool_logical_shape_matches(original, (false, 101, 200), true, true);
    let memory = pool_logical_shape_matches(original, (false, 100, 201), true, true);
    let image = pool_logical_shape_matches(original, original, false, true);
    let home = pool_logical_shape_matches(original, original, true, false);
    assert(exact && !canary && !cpu && !memory && !image && !home); // checks pool_logical_shape_rule with pool_model_records::pool_shape_requires_every_original_coordinate in pool_management_plan::retained_record_fields_and_generation_keep_the_original_shape
}

}
