#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_timing_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartupOutcome {
    Success,
    Failure,
    Cancelled,
}

impl StartupOutcome {
    #[cfg_attr(verus_keep_ghost, verus_spec(label => ensures startup_outcome_label_rule(self, label)))]
    pub fn label(self) -> &'static str {
        match self {
            Self::Success => "ok",
            Self::Failure => "error",
            Self::Cancelled => "cancelled",
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(outcome =>
    ensures startup_outcome_rule(result, outcome)
))]
pub fn startup_outcome(result: Option<bool>) -> StartupOutcome {
    match result {
        Some(true) => StartupOutcome::Success,
        Some(false) => StartupOutcome::Failure,
        None => StartupOutcome::Cancelled,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(emit =>
    ensures startup_cancelled_rule(finished, emit)
))]
pub fn startup_cancelled(finished: bool) -> Option<StartupOutcome> {
    if finished { None } else { Some(StartupOutcome::Cancelled) }
}

#[cfg_attr(verus_keep_ghost, verus_spec(label => ensures startup_correlation_label_rule(value, label)))]
pub fn startup_correlation_label(value: Option<&str>) -> &str {
    match value {
        Some(value) => value,
        None => "unknown",
    }
}
