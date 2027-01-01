verus! {

pub open spec fn reopen_output_receipt_rule<Receipt>(
    receipt: Option<Receipt>,
    lost: bool,
    result: Result<Option<Receipt>, ()>,
) -> bool {
    if lost && receipt is None {
        result == Err(())
    } else {
        result == Ok(receipt)
    }
}

pub open spec fn reopen_recording_failure_rule(
    failure: ReopenRecordingFailure,
    terminal_discontinuity: bool,
    result: ReopenRecordingAction,
) -> bool {
    let terminal = terminal_discontinuity && failure is ReopenOutputDiscontinuity;
    match result {
        ReopenRecordingAction::Retry => failure is Unavailable,
        ReopenRecordingAction::TerminalDiscontinuity => terminal,
        ReopenRecordingAction::Refuse => !(failure is Unavailable) && !terminal,
    }
}

pub open spec fn reopen_output_failure_rule<T, E>(
    opening: Option<Result<T, E>>,
    output_error: E,
    result: E,
) -> bool {
    match opening {
        Some(Err(error)) => result == error,
        _ => result == output_error,
    }
}

}
