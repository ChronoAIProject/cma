//! Pure scope, request and consumption rules for one receiver retry.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("file_receiver_retry_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RetryOperation {
    Read,
    ConditionalWrite,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetryFrame<'a> {
    Status,
    ListFiles,
    ReadFile,
    WriteFile {
        directory: bool,
        expected: Option<&'a [u8]>,
    },
    Other,
}

// Rule — Scope a receiver retry to the original eight-second negotiation window.
#[cfg_attr(verus_keep_ghost, verus_spec(seconds => ensures receiver_retry_window_rule(seconds)))]
pub fn receiver_retry_window_seconds() -> u64 {
    8
}

// Rule — Allow status for both modes, reads for read scope, and only conditional file edits for write scope.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures receiver_retry_frame_rule(operation, frame, allowed),
))]
pub fn receiver_retry_accepts(operation: RetryOperation, frame: RetryFrame<'_>) -> bool {
    match (operation, frame) {
        (_, RetryFrame::Status)
        | (RetryOperation::Read, RetryFrame::ListFiles | RetryFrame::ReadFile) => true,
        (
            RetryOperation::ConditionalWrite,
            RetryFrame::WriteFile {
                directory: false,
                expected: Some(digest),
            },
        ) => receiver_retry_valid_digest(digest),
        _ => false,
    }
}

// Rule — A conditional file edit carries exactly 64 ASCII hexadecimal bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    ensures receiver_retry_digest_rule(digest@, accepted),
))]
pub fn receiver_retry_valid_digest(digest: &[u8]) -> bool {
    if digest.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= digest@.len() == 64,
            forall|i: int| 0 <= i < index ==> receiver_hex_byte(#[trigger] digest@[i]),
        decreases digest@.len() - index,
    ))]
    while index < digest.len() {
        if !matches!(digest[index], b'0'..=b'9' | b'a'..=b'f' | b'A'..=b'F') {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!receiver_hex_byte(digest@[index as int]));
                assert(!receiver_retry_digest(digest@));
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Consume the unused retry only strictly before the observed deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(consumed =>
    ensures receiver_retry_take_rule(remaining, used, consumed),
))]
pub fn receiver_retry_can_take(remaining: Option<(u64, u32)>, used: bool) -> bool {
    match remaining {
        Some((seconds, nanos)) => (seconds != 0 || nanos != 0) && !used,
        None => false,
    }
}
