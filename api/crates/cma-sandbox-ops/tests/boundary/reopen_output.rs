use cma_sandbox_ops::worker::lifecycle::reopen_output_rules::{
    reopen_output_failure, reopen_output_receipt, reopen_recording_failure,
    ReopenRecordingAction as Action, ReopenRecordingFailure as Failure,
};

#[test]
fn receipts_keep_identity_and_only_receiptless_loss_refuses() {
    assert_eq!(reopen_output_receipt(Some(71), true), Ok(Some(71)));
    assert_eq!(reopen_output_receipt(Some(72), false), Ok(Some(72)));
    assert_eq!(reopen_output_receipt::<u64>(None, true), Err(()));
    assert_eq!(reopen_output_receipt::<u64>(None, false), Ok(None));
}

#[test]
fn only_unavailable_retries_and_the_terminal_flag_qualifies_discontinuity() {
    for terminal in [false, true] {
        for (failure, action) in [
            (Failure::NotFound, Action::Refuse),
            (Failure::StaleGeneration, Action::Refuse),
            (Failure::InvalidState, Action::Refuse),
            (Failure::Corrupt, Action::Refuse),
            (Failure::CapacityExceeded, Action::Refuse),
            (Failure::Unavailable, Action::Retry),
            (
                Failure::ReopenOutputDiscontinuity,
                if terminal {
                    Action::TerminalDiscontinuity
                } else {
                    Action::Refuse
                },
            ),
        ] {
            assert_eq!(reopen_recording_failure(failure, terminal), action);
        }
    }
}

#[test]
fn only_observed_opening_error_overrides_output_failure() {
    assert_eq!(
        reopen_output_failure(Some(Err::<(), _>("opener")), "output"),
        "opener",
    );
    assert_eq!(reopen_output_failure(Some(Ok(())), "output"), "output");
    assert_eq!(reopen_output_failure::<(), _>(None, "output"), "output");
}
