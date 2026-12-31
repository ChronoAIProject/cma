use cma_core_store::agent_log_segments::capture_budget::rules::{
    sizing_read, sizing_start, SizingRead, SizingStart,
};
use vstd::prelude::*;

verus! {

fn certificate_lookup_requires_a_nonempty_tail() {
    let empty = sizing_start(0, Some(7u64));
    let proof = sizing_start(1, Some(7u64));
    let fallback = sizing_start(1, None::<u64>);
    assert(empty is Conflict && (proof matches SizingStart::ReadProof(7)) && fallback is Uncertified); // checks capture_sizing_start_rule with certificate_lookup_requires_a_nonempty_tail in agent_log_capture_budget::active_tail_guard_precedes_the_certificate_point_and_source_reads
}

fn a_fitting_certificate_selects_the_latest_point_even_when_the_tail_is_large() {
    let exact = sizing_read(Some(40), 80, 40);
    let oversized = sizing_read(Some(41), 80, 40);
    let tail = sizing_read(None, 80, 40);
    let aggregate = sizing_read(None, 80, 80);
    assert(exact is Latest && (oversized matches SizingRead::OverBudget(41)) // checks capture_sizing_read_rule with a_fitting_certificate_selects_the_latest_point_even_when_the_tail_is_large in agent_log_capture_budget::certificate_precedes_tail_size_and_missing_certificate_uses_the_full_tail
        && (tail matches SizingRead::OverBudget(80)) && aggregate is Aggregate);
}

}
