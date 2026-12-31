#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("diagnostic_context_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scoped_context_rule(observed, result)))]
pub fn scoped_context<T, E>(observed: Result<T, E>) -> Option<T> {
    observed.ok()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct BackgroundLabels {
    pub route: &'static str,
    pub request_hash: &'static str,
    pub worker: &'static str,
    pub phase: &'static str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures background_labels_rule(worker, result)))]
pub fn background_labels(worker: &'static str) -> BackgroundLabels {
    BackgroundLabels {
        route: "none",
        request_hash: "none",
        worker,
        phase: "unspecified",
    }
}

// Rule — Keep both owned labels, the worker and phase labels, and the supplied work in their original positions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scope_inputs_rule(labels, work, result)))]
pub fn scope_inputs<Label, Work>(
    labels: (Label, Label, &'static str, &'static str),
    work: Work,
) -> ((Label, Label, &'static str, &'static str), Work) {
    (labels, work)
}
