use cma_usage::{completeness_contract::text_valid, v2_parent};
use vstd::prelude::*;

verus! {

pub fn check_v2_parent(cohort: &str)
    requires text_valid(cohort@),
{
    let inside_shard = v2_parent(cohort, Some(1), Some(15));
    assert(inside_shard); // checks v2_parent_rule as stored_v2_parent with check_v2_parent in store::budget::certification::tests::stored_v2_certification_checks_cohort_generation_and_shard
    let outside_shard = v2_parent(cohort, Some(1), Some(16));
    assert(!outside_shard);
    let no_shard = v2_parent(cohort, Some(1), None);
    assert(no_shard);
    let no_generation = v2_parent(cohort, None, None);
    assert(!no_generation);
    let zero_generation = v2_parent(cohort, Some(0), None);
    assert(!zero_generation);
}

}
