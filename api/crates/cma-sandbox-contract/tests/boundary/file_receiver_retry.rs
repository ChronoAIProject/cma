use cma_sandbox_contract::file_receiver_retry::{
    deadline, scope_conditional_write, scope_read, take,
};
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

#[tokio::test(start_paused = true)]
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
    scope_read(async {
        tokio::time::advance(std::time::Duration::from_secs(8)).await;
        assert!(!take());
    })
    .await;
}

#[test]
fn conditional_digest_requires_exact_length_and_ascii_hex() {
    assert!(receiver_retry_valid_digest(&[b'A'; 64]));
    assert!(receiver_retry_valid_digest(&[b'f'; 64]));
    assert!(!receiver_retry_valid_digest(&[b'A'; 63]));
    assert!(!receiver_retry_valid_digest(&[b'g'; 64]));
}

#[tokio::test(start_paused = true)]
async fn native_wire_frames_keep_the_same_scoped_deadline() {
    use cma_runtime_wire::agent_filesystem::AgentFileWriteRequest;
    use cma_runtime_wire::runtime_status::RuntimeStatusRequest;
    use cma_runtime_wire::wire::RequestFrame;

    let status = RequestFrame::RuntimeStatus(RuntimeStatusRequest {
        sandbox_id: "sandbox-a".into(),
        generation: 7,
        home_identity: "a".repeat(43),
    });
    let write = AgentFileWriteRequest {
        owner_access: true,
        protected_paths: Vec::new(),
        sandbox_id: "sandbox-a".into(),
        runtime_generation: 7,
        boot_id: "boot-a".into(),
        path: "notes.md".into(),
        expected_sha256: Some("A".repeat(64)),
        content_base64: String::new(),
        directory: false,
    };
    assert!(deadline(&status).is_none());
    scope_read(async {
        assert!(deadline(&status).is_some());
        assert!(deadline(&RequestFrame::WriteAgentFile(write.clone())).is_none());
    })
    .await;
    scope_conditional_write(async {
        let expected = deadline(&status).unwrap();
        assert_eq!(
            deadline(&RequestFrame::WriteAgentFile(write.clone())),
            Some(expected)
        );
        let directory = AgentFileWriteRequest {
            directory: true,
            ..write
        };
        assert!(deadline(&RequestFrame::WriteAgentFile(directory)).is_none());
    })
    .await;
}
