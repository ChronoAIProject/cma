use cma_usage::{report_submission_rules::*, sandbox_metrics::MetricsError};
use vstd::prelude::*;

verus! {

fn check_submission_retry() {
    let first = retry_submission(Some(&MetricsError::Unavailable), 0);
    assert(first == Some(25)); // checks retry_submission_rule as export_retry_submission with check_submission_retry in report_submission::keeps_admission_and_completion_precedence
    let one_retry = retry_submission(Some(&MetricsError::Unavailable), 1);
    let final_attempt = retry_submission(Some(&MetricsError::Unavailable), 2);
    let fatal = retry_submission(Some(&MetricsError::NotFound), 0);
    let accepted = retry_submission(None, 0);
    assert(one_retry == Some(50) && final_attempt.is_none() && fatal.is_none() && accepted.is_none());
}

fn check_submission_wait(pending: bool, workers: usize) {
    let wait = wait_for_submission(pending, workers);
    assert(wait == (pending && workers > 0)); // checks wait_for_submission_rule as export_wait_for_submission with check_submission_wait in report_submission::keeps_admission_and_completion_precedence
    let pending_worker = wait_for_submission(true, 1);
    let no_worker = wait_for_submission(true, 0);
    let ready = wait_for_submission(false, 8);
    assert(pending_worker && !no_worker && !ready);
}

fn check_completion_action(observed: &str, expected: &str) {
    let event = completion_action(CompletionEvent::Report(observed), expected);
    assert((event is Read) == (observed@ == expected@)); // checks completion_action_rule as export_completion_action with check_completion_action in report_submission::keeps_admission_and_completion_precedence
    let same = completion_action(CompletionEvent::Report(expected), expected);
    let lagged = completion_action(CompletionEvent::Lagged, expected);
    let probe = completion_action(CompletionEvent::ProbeDeadline, expected);
    let closed = completion_action(CompletionEvent::Closed, expected);
    assert(same is Read && lagged is Read && probe is Read && closed is Unavailable);
}
}
