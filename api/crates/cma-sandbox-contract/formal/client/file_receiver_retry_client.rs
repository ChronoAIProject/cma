use cma_sandbox_contract::file_receiver_retry_rules::{
    RetryFrame, RetryOperation, receiver_retry_accepts, receiver_retry_can_take,
    receiver_retry_valid_digest, receiver_retry_window_seconds,
};
use vstd::prelude::*;

verus! {

pub fn check_receiver_retry_window() {
    let seconds = receiver_retry_window_seconds();
    assert(seconds == 8); // checks receiver_retry_window_rule with file_receiver_retry_client::check_receiver_retry_window in file_receiver_retry::scope_window_is_eight_seconds
}

pub fn check_receiver_retry_frame() {
    let status = receiver_retry_accepts(RetryOperation::ConditionalWrite, RetryFrame::Status);
    let list = receiver_retry_accepts(RetryOperation::Read, RetryFrame::ListFiles);
    let no_precondition = receiver_retry_accepts(
        RetryOperation::ConditionalWrite,
        RetryFrame::WriteFile { directory: false, expected: None },
    );
    assert(status && list && !no_precondition); // checks receiver_retry_frame_rule with file_receiver_retry_client::check_receiver_retry_frame in file_receiver_retry::read_and_conditional_write_keep_the_original_frame_gate
    let denied = receiver_retry_accepts(RetryOperation::ConditionalWrite, RetryFrame::ReadFile);
    assert(!denied);
}

pub fn check_receiver_retry_take() {
    let before = receiver_retry_can_take(Some((0, 1)), false);
    let equal = receiver_retry_can_take(Some((0, 0)), false);
    let after = receiver_retry_can_take(None, false);
    let used = receiver_retry_can_take(Some((2, 0)), true);
    assert(before && !equal && !after && !used); // checks receiver_retry_take_rule with file_receiver_retry_client::check_receiver_retry_take in file_receiver_retry::one_unused_retry_is_consumed_only_before_the_deadline
}

pub fn check_receiver_retry_digest() {
    let full = [65u8; 64];
    let short = [65u8; 63];
    let accepted = receiver_retry_valid_digest(full.as_slice());
    let refused = receiver_retry_valid_digest(short.as_slice());
    assert(accepted && !refused); // checks receiver_retry_digest_rule with file_receiver_retry_client::check_receiver_retry_digest in file_receiver_retry::conditional_digest_requires_exact_length_and_ascii_hex
}

}
