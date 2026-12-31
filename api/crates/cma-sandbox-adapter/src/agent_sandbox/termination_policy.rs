#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("termination_policy_spec.rs");

pub type TerminationObservation<'a, Time> = (Option<&'a str>, Option<&'a Time>);

/// An unfinished current termination still takes precedence over prior state.
/// Only the observed reason establishes OOM. Exit status alone is insufficient.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures runtime_termination_rule(current, previous, result)))]
pub fn runtime_termination_evidence<'a, Time>(
    current: Option<TerminationObservation<'a, Time>>,
    previous: Option<TerminationObservation<'a, Time>>,
) -> Option<(bool, &'a Time)> {
    let (reason, finished_at) = match current {
        Some(observed) => observed,
        None => previous?,
    };
    Some((reason == Some("OOMKilled"), finished_at?))
}
