#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("outcome_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == phase_success_rule(outcome)))]
pub fn counts_as_success(outcome: &str) -> bool {
    outcome == "ok" || outcome == "idle" || outcome == "attempted"
}

type Labels<const N: usize> = [(&'static str, &'static str); N];
type Series<const N: usize> = (&'static str, Labels<N>);

// Rule — Count every outcome once using the original worker, phase and outcome labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_counter_rule(worker, phase, outcome, result)))]
pub fn completion_counter(
    worker: &'static str,
    phase: &'static str,
    outcome: &'static str,
) -> (Series<3>, u64) {
    (
        (
            "cma_worker_operations_total",
            [("worker", worker), ("phase", phase), ("outcome", outcome)],
        ),
        1,
    )
}

// Rule — Record phase health for a successful outcome using the original worker and phase labels.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_gauge_rule(worker, phase, outcome, result)))]
pub fn completion_gauge(
    worker: &'static str,
    phase: &'static str,
    outcome: &'static str,
) -> Option<Series<2>> {
    if counts_as_success(outcome) {
        Some((
            "cma_worker_phase_success_timestamp_seconds",
            [("worker", worker), ("phase", phase)],
        ))
    } else {
        None
    }
}
