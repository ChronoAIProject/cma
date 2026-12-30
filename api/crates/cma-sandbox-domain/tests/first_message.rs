use cma_sandbox_domain::first_message::{FirstMessageDelivery, FirstMessageRecord};
use cma_sandbox_domain::SandboxModelError;

#[test]
fn first_message_keeps_legacy_storage_and_dispatch_refusal_order() {
    let at = "2026-01-02T03:04:05Z";
    let mut message = FirstMessageRecord::new("creation-1", "hello", at).unwrap();
    let wire = serde_json::to_string(&message).unwrap();
    assert_eq!(
        wire,
        concat!(
            r#"{"origin_key":"creation-1","text":"hello","payload_sha256":"#,
            r#""2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824","purpose":"task","#,
            r#""state":"queued","attempt":0,"recovery_generation":0,"fence_sequence":0,"dispatch_generation":0,"#,
            r#""queued_at":"2026-01-02T03:04:05Z"}"#,
        )
    );
    assert_eq!(
        serde_json::from_str::<FirstMessageRecord>(&wire).unwrap(),
        message
    );

    assert_eq!(
        message.fence_dispatch(0, 1, at.into()),
        Err(SandboxModelError::invalid_value(
            "agent.conversation.first_message.dispatch_fence",
        ))
    );
    assert_eq!(message.state, FirstMessageDelivery::Queued);
    assert_eq!(message.attempt, 0);

    assert_eq!(
        message.fence_dispatch_for(2, 3, 4, "invalid".into()),
        Err(SandboxModelError::invalid_value(
            "agent.conversation.first_message",
        ))
    );
    assert_eq!(message.state, FirstMessageDelivery::DispatchFenced);
    assert_eq!(message.attempt, 1);
    assert_eq!(message.fence_sequence, 3);
    assert_eq!(message.dispatch_generation, 4);
    assert_eq!(message.turn_sequence, Some(2));
}
