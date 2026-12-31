verus! {

pub open spec fn retry_submission_rule(
    outcome: Option<&MetricsError>, attempt: u8, result: Option<u64>,
) -> bool {
    let retry = (outcome matches Some(error) && *error is Unavailable) && attempt < 2;
    match result {
        Some(milliseconds) => retry && milliseconds as int == 25 * (attempt as int + 1),
        None => !retry,
    }
}

pub open spec fn wait_for_submission_rule(pending: bool, workers: usize, result: bool) -> bool {
    result <==> pending && workers != 0
}

pub open spec fn completion_action_rule(
    event: CompletionEvent<'_>, report_id: &str, result: CompletionAction,
) -> bool {
    let matches_report = event matches CompletionEvent::Report(id) && id@ == report_id@;
    match result {
        CompletionAction::Wait => event is Report && !matches_report,
        CompletionAction::Read => matches_report || event is Lagged || event is ProbeDeadline,
        CompletionAction::Unavailable => event is Closed,
    }
}
}
