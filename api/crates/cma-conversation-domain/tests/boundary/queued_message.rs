use cma_conversation_domain::queued_message::{
    queued_message_origin, queued_message_origin_sequence, queued_message_transition,
    QueuedAgentMessage, QueuedMessageAction, QueuedMessageFence, QueuedMessageState,
    QueuedMessageTransition,
};

#[test]
fn queued_records_refuse_invalid_content_or_fence_shape() {
    use QueuedMessageState::{Delivered, DispatchFenced, Queued, RecoveryRequired};

    let time = "2026-01-02T03:04:05Z";
    assert!(QueuedAgentMessage::new(0, "text".into(), time.into()).is_err());
    assert!(QueuedAgentMessage::new(1, "\u{2003}\n".into(), time.into()).is_err());
    let at_limit = "é".repeat(131_072);
    assert!(QueuedAgentMessage::new(1, at_limit.clone(), time.into()).is_ok());
    assert!(QueuedAgentMessage::new(1, at_limit + "x", time.into()).is_err());
    let mut message = QueuedAgentMessage::new(1, "message".into(), time.into()).unwrap();
    for state in [Queued, DispatchFenced, Delivered, RecoveryRequired] {
        message.state = state;
        message.dispatch_fenced_at = None;
        assert_eq!(message.validate().is_ok(), state == Queued);
        message.dispatch_fenced_at = Some(time.into());
        assert_eq!(message.validate().is_ok(), state != Queued);
    }
}

#[test]
fn queued_origins_keep_the_retained_parse_boundary() {
    assert_eq!(queued_message_origin(1), "queued-message:1");
    assert_eq!(
        queued_message_origin_sequence("queued-message:+01"),
        Some(1)
    );
    assert_eq!(
        queued_message_origin_sequence("queued-message:18446744073709551615"),
        Some(u64::MAX)
    );
    for origin in [
        "queued-message:0",
        "queued-message:18446744073709551616",
        "queued-message: 1",
        "message:1",
    ] {
        assert_eq!(queued_message_origin_sequence(origin), None);
    }
}

#[test]
fn queued_records_refuse_a_mismatched_digest() {
    let time = "2026-01-02T03:04:05Z";
    let mut message = QueuedAgentMessage::new(1, "message".into(), time.into()).unwrap();
    assert!(message.validate().is_ok());
    let digest_for_other_text =
        QueuedAgentMessage::new(1, "another message".into(), time.into()).unwrap();
    message.payload_sha256 = digest_for_other_text.payload_sha256;
    assert!(message.validate().is_err());
}

#[test]
fn queued_transition_preserves_the_exact_dispatch_fence() {
    use QueuedMessageAction::{Deliver, FenceDispatch, RequireRecovery, RetryPreWrite};
    use QueuedMessageState::{Delivered, DispatchFenced, Queued, RecoveryRequired};

    let time = "2026-01-02T03:04:05Z";
    assert_eq!(
        queued_message_transition(Queued, FenceDispatch(time.into())),
        Some(QueuedMessageTransition {
            state: DispatchFenced,
            fence: QueuedMessageFence::Replace(Some(time.into())),
        }),
    );
    for state in [DispatchFenced, RecoveryRequired, Delivered] {
        assert!(queued_message_transition(state, FenceDispatch(time.into())).is_none());
    }
    for state in [DispatchFenced, RecoveryRequired] {
        assert_eq!(
            queued_message_transition(state, Deliver),
            Some(QueuedMessageTransition {
                state: Delivered,
                fence: QueuedMessageFence::Keep,
            }),
        );
    }
    assert!(queued_message_transition(Queued, Deliver).is_none());
    assert!(queued_message_transition(RecoveryRequired, RetryPreWrite).is_none());
    assert!(queued_message_transition(Delivered, RequireRecovery).is_none());

    let mut message = QueuedAgentMessage::new(1, "sample".into(), time.into()).unwrap();
    let original = message.clone();
    assert!(message.mark_delivered().is_err());
    assert_eq!(message, original);
    message.fence_dispatch(time.into()).unwrap();
    message.require_recovery().unwrap();
    assert_eq!(message.dispatch_fenced_at.as_deref(), Some(time));
    message.mark_execution_observed().unwrap();
    assert_eq!(message.state, Delivered);
    assert_eq!(message.dispatch_fenced_at.as_deref(), Some(time));

    let mut retry = original.clone();
    retry.fence_dispatch(time.into()).unwrap();
    retry.retry_after_pre_write_failure().unwrap();
    assert_eq!(retry, original);

    let mut invalid_clock = original;
    assert!(invalid_clock.fence_dispatch("invalid".into()).is_err());
    assert_eq!(invalid_clock.state, DispatchFenced);
    assert_eq!(invalid_clock.dispatch_fenced_at.as_deref(), Some("invalid"));
}
