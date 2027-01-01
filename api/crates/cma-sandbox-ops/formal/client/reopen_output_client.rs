use cma_sandbox_ops::worker::lifecycle::reopen_output_rules::{
    reopen_output_failure, reopen_output_receipt, reopen_recording_failure, ReopenRecordingAction,
    ReopenRecordingFailure,
};
use vstd::prelude::*;

verus! {

pub fn check_reopen_output_receipt_rule(receipt: u64) {
    let received = reopen_output_receipt(Some(receipt), true);
    let gap = reopen_output_receipt::<u64>(None, true);
    let absent = reopen_output_receipt::<u64>(None, false);
    assert(received == Ok(Some(receipt)) && gap == Err(()) && absent == Ok(None)); // checks reopen_output_receipt_rule with reopen_output_client::check_reopen_output_receipt_rule in reopen_output::receipts_keep_identity_and_only_receiptless_loss_refuses
}

pub fn check_reopen_recording_failure_rule() {
    use ReopenRecordingAction as Action;
    use ReopenRecordingFailure as Failure;
    let retry = reopen_recording_failure(Failure::Unavailable, true);
    let terminal = reopen_recording_failure(Failure::ReopenOutputDiscontinuity, true);
    let nonterminal = reopen_recording_failure(Failure::ReopenOutputDiscontinuity, false);
    let corrupt = reopen_recording_failure(Failure::Corrupt, true);
    assert(retry == Action::Retry && terminal == Action::TerminalDiscontinuity && nonterminal == Action::Refuse && corrupt == Action::Refuse); // checks reopen_recording_failure_rule with reopen_output_client::check_reopen_recording_failure_rule in reopen_output::only_unavailable_retries_and_the_terminal_flag_qualifies_discontinuity
}

pub fn check_reopen_output_failure_rule(opening_error: u64, output_error: u64) {
    let refusal = reopen_output_failure(Some(Err::<(), _>(opening_error)), output_error);
    let success = reopen_output_failure(Some(Ok(())), output_error);
    let pending = reopen_output_failure::<(), _>(None, output_error);
    assert(refusal == opening_error && success == output_error && pending == output_error); // checks reopen_output_failure_rule with reopen_output_client::check_reopen_output_failure_rule in reopen_output::only_observed_opening_error_overrides_output_failure
}

}
