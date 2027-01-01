use cma_core_store::compared::rules::*;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

pub fn a_comparison_reads_both_values() {
    let equal = same_values(Compared { actual: &1u8, expected: &1u8, equal: same });
    let changed = same_values(Compared { actual: &2u8, expected: &1u8, equal: same });
    let swapped = same_values(Compared { actual: &1u8, expected: &2u8, equal: same });
    assert(equal && !changed && !swapped); // checks compared_values_rule as compared-values with compared_client::a_comparison_reads_both_values in compared::a_comparison_reads_both_values
}

}
