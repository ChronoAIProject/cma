use cma_sandbox_contract::file_receiver_retry::{scope_conditional_write, scope_read, take};
use cma_sandbox_contract::file_receiver_retry_rules::{
    receiver_retry_accepts, receiver_retry_can_take, receiver_retry_valid_digest,
    receiver_retry_window_seconds, RetryFrame, RetryOperation,
};

#[test]
fn scope_window_is_eight_seconds() {
    assert_eq!(receiver_retry_window_seconds(), 8);
}

#[test]
fn read_and_conditional_write_keep_the_original_frame_gate() {
    let upper = [b'A'; 64];
    let bad = [b'g'; 64];
    let edit = |expected| RetryFrame::WriteFile {
        directory: false,
        expected,
    };
    assert!(receiver_retry_accepts(
        RetryOperation::ConditionalWrite,
        RetryFrame::Status
    ));
    assert!(receiver_retry_accepts(
        RetryOperation::Read,
        RetryFrame::ListFiles
    ));
    assert!(!receiver_retry_accepts(
        RetryOperation::ConditionalWrite,
        RetryFrame::ReadFile
    ));
    assert!(!receiver_retry_accepts(
        RetryOperation::ConditionalWrite,
        edit(None)
    ));
    assert!(receiver_retry_accepts(
        RetryOperation::ConditionalWrite,
        edit(Some(&upper))
    ));
    assert!(!receiver_retry_accepts(
        RetryOperation::ConditionalWrite,
        edit(Some(&upper[..63]))
    ));
    assert!(!receiver_retry_accepts(
        RetryOperation::ConditionalWrite,
        edit(Some(&bad))
    ));
    assert!(!receiver_retry_accepts(
        RetryOperation::ConditionalWrite,
        RetryFrame::WriteFile {
            directory: true,
            expected: Some(&upper)
        },
    ));
}

#[tokio::test]
async fn one_unused_retry_is_consumed_only_before_the_deadline() {
    assert!(receiver_retry_can_take(Some((0, 1)), false));
    assert!(!receiver_retry_can_take(Some((0, 0)), false));
    assert!(!receiver_retry_can_take(None, false));
    assert!(!receiver_retry_can_take(Some((2, 0)), true));

    assert!(!take());
    scope_read(async {
        assert!(take());
        assert!(!take());
        scope_conditional_write(async {
            assert!(take());
            assert!(!take());
        })
        .await;
        assert!(!take());
    })
    .await;
    assert!(!take());
}

#[test]
fn conditional_digest_requires_exact_length_and_ascii_hex() {
    assert!(receiver_retry_valid_digest(&[b'A'; 64]));
    assert!(receiver_retry_valid_digest(&[b'f'; 64]));
    assert!(!receiver_retry_valid_digest(&[b'A'; 63]));
    assert!(!receiver_retry_valid_digest(&[b'g'; 64]));
}
