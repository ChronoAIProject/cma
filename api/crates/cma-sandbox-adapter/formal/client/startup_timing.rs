use cma_sandbox_adapter::startup_timing_policy::{startup_cancelled, startup_correlation_label, startup_outcome, StartupOutcome};
use vstd::prelude::*;

verus! {
pub fn check_startup_outcome() {
    let success = startup_outcome(Some(true));
    let error = startup_outcome(Some(false));
    let cancelled = startup_outcome(None);
    assert(success == StartupOutcome::Success && error == StartupOutcome::Failure && cancelled == StartupOutcome::Cancelled); // checks startup_outcome_rule with check_startup_outcome in startup_timing::startup_outcomes_keep_original_trace_labels
}

pub fn check_startup_cancelled() {
    let outstanding = startup_cancelled(false);
    let completed = startup_cancelled(true);
    assert(outstanding == Some(StartupOutcome::Cancelled) && completed is None); // checks startup_cancelled_rule with check_startup_cancelled in startup_timing::startup_outcomes_keep_original_trace_labels
}

pub fn check_startup_correlation_label() {
    let present = startup_correlation_label(Some("digest"));
    let absent = startup_correlation_label(None);
    assert(present@ == "digest"@ && absent@ == "unknown"@); // checks startup_correlation_label_rule with check_startup_correlation_label in startup_timing::startup_outcomes_keep_original_trace_labels
}
pub fn check_startup_outcome_label() {
    let success = StartupOutcome::Success.label();
    let failure = StartupOutcome::Failure.label();
    let cancelled = StartupOutcome::Cancelled.label();
    assert(success@ == "ok"@ && failure@ == "error"@ && cancelled@ == "cancelled"@); // checks startup_outcome_label_rule with check_startup_outcome_label in startup_timing::startup_outcomes_keep_original_trace_labels
}
}
