use cma_sandbox_contract::ingress_budget::sizing_rules::{allocation_size_prefix, allocation_total, initial_floors_fit, with_process_floor};
use vstd::prelude::*;

verus! {

pub fn check_initial_floors_fit() {
    let available = initial_floors_fit(13, 3, 5, 4);
    assert(available); // checks initial_ingress_floors_rule with sizing_rules_client::check_initial_floors_fit in sizing_rules::initial_floors_fit_handles_exact_bounds
    let exact = initial_floors_fit(12, 3, 5, 4);
    assert(!exact);
    let no_control = initial_floors_fit(13, 0, 5, 4);
    assert(!no_control);
    let overflow = initial_floors_fit(13, usize::MAX, 5, 4);
    assert(!overflow);
}

pub fn check_with_process_floor() {
    let next = with_process_floor(21, 4, 3, 5, 8);
    assert(next == Some(13)); // checks ingress_process_floor_rule with sizing_rules_client::check_with_process_floor in sizing_rules::with_process_floor_handles_exact_bounds
    let exact = with_process_floor(20, 4, 3, 5, 8);
    assert(exact is None);
    let overflow = with_process_floor(21, 4, 3, usize::MAX, 1);
    assert(overflow is None);
}

pub fn check_allocation_total() {
    let allocations = [7usize, 3usize];
    let total = allocation_total(&allocations);
    reveal_with_fuel(allocation_size_prefix, 4);
    assert(total == Some(10)); // checks ingress_allocation_total_rule with sizing_rules_client::check_allocation_total in sizing_rules::allocation_total_keeps_exact_bytes_and_refusal_phase
    let overflow = [usize::MAX, 1usize];
    let refused = allocation_total(&overflow);
    assert(refused is None);
}

}
