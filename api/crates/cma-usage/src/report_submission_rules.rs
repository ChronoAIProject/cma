use crate::sandbox_metrics::MetricsError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("report_submission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    retry_submission_rule(outcome, attempt, result)
))]
pub fn retry_submission(outcome: Option<&MetricsError>, attempt: u8) -> Option<u64> {
    match (outcome, attempt) {
        (Some(MetricsError::Unavailable), 0) => Some(25),
        (Some(MetricsError::Unavailable), 1) => Some(50),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    wait_for_submission_rule(pending, workers, result)
))]
pub fn wait_for_submission(pending: bool, workers: usize) -> bool {
    pending && workers > 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletionEvent<'a> {
    Report(&'a str),
    Lagged,
    Closed,
    ProbeDeadline,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletionAction {
    Wait,
    Read,
    Unavailable,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    completion_action_rule(event, report_id, result)
))]
pub fn completion_action(event: CompletionEvent<'_>, report_id: &str) -> CompletionAction {
    match event {
        CompletionEvent::Report(id) if id != report_id => CompletionAction::Wait,
        CompletionEvent::Closed => CompletionAction::Unavailable,
        CompletionEvent::Report(_) | CompletionEvent::Lagged | CompletionEvent::ProbeDeadline => {
            CompletionAction::Read
        }
    }
}
