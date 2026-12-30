use cma_conversation_domain::queued_message::{
    queued_message_transition, QueuedAgentMessage, QueuedMessageAction, QueuedMessageFence,
    QueuedMessageState, QueuedMessageTransition,
};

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
