use cma_core_store::agent_capacity_recovery::lineage_bounds::{
    recovery_lineage_budget_step, recovery_lineage_page, LineagePage,
};
use vstd::prelude::*;

verus! {

fn page_size_routes_before_consuming() {
    let short = recovery_lineage_page(127, 128);
    let full = recovery_lineage_page(128, 128);
    let excess = recovery_lineage_page(129, 128);
    let ghost expected = short is Complete && full is Continue && excess is Oversized;
    assert(expected); // checks recovery_lineage_page_rule with capacity_lineage_bounds_client::page_size_routes_before_consuming in recovery_lineage_bounds::page_outcome_uses_the_exact_limit
}

fn child_budget_preserves_both_totals() {
    let last = recovery_lineage_budget_step(511, 8388606, 2, 512, 8388608);
    let too_many = recovery_lineage_budget_step(512, 0, 1, 512, 8388608);
    let too_large = recovery_lineage_budget_step(0, 8388608, 1, 512, 8388608);
    let overflow = recovery_lineage_budget_step(0, usize::MAX, 1, 512, usize::MAX);
    let ghost expected = last == Some((512usize, 8388608usize)) && too_many is None
        && too_large is None && overflow is None;
    assert(expected); // checks recovery_lineage_budget_rule with capacity_lineage_bounds_client::child_budget_preserves_both_totals in recovery_lineage_bounds::child_budget_accepts_exact_caps_and_refuses_excess
}

}
