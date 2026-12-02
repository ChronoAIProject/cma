use super::*;
use crate::AdapterError;

#[test]
fn updates_are_the_published_acp_schema_types() {
    let update = SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::from("hello")));
    let json = serde_json::to_value(&update).expect("ACP update serializes");
    assert_eq!(json["sessionUpdate"], "agent_message_chunk");
    let decoded: SessionUpdate = serde_json::from_value(json).expect("ACP update deserializes");
    assert!(matches!(decoded, SessionUpdate::AgentMessageChunk(_)));
}

#[test]
fn stop_reasons_keep_the_acp_wire_vocabulary() {
    for (reason, expected) in [
        (TurnStopReason::EndTurn, "end_turn"),
        (TurnStopReason::MaxTokens, "max_tokens"),
        (TurnStopReason::MaxTurnRequests, "max_turn_requests"),
        (TurnStopReason::Refusal, "refusal"),
        (TurnStopReason::Cancelled, "cancelled"),
    ] {
        assert_eq!(
            serde_json::to_value(reason).expect("stop reason serializes"),
            expected
        );
    }
}

#[tokio::test]
async fn conversation_input_waits_for_a_local_write_receipt() {
    let sender = ConversationInputSender::spawn(1, |_| async { Ok(()) });
    assert!(matches!(
        sender.send_classified(ConversationInput::Cancel).await,
        ConversationSendOutcome::WriteConfirmed
    ));
}

#[tokio::test]
async fn writer_failure_is_ambiguous_and_retires_that_generation() {
    let sender = ConversationInputSender::spawn(1, |_| async {
        Err(AdapterError::Rejected("socket refused the frame".into()))
    });
    assert!(matches!(
        sender.send_classified(ConversationInput::Cancel).await,
        ConversationSendOutcome::Ambiguous(AdapterError::Rejected(detail))
            if detail.contains("socket refused")
    ));
    tokio::task::yield_now().await;
    assert!(matches!(
        sender.send(ConversationInput::Cancel).await,
        Err(AdapterError::Unavailable(_))
    ));
}

#[test]
fn delivery_receipt_unwraps_plain_and_retained_runtime_output_only() {
    use crate::ingress_budget::{
        AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
    };
    use crate::{RuntimeOutputReceipt, RuntimeOutputSource, RuntimeOutputUpdate};

    let (ack, _rx) = tokio::sync::mpsc::channel(1);
    let source = RuntimeOutputSource {
        stream_id: "d99003d1-0c3c-46cd-aa47-9bbdbed50b12".into(),
        cursor: 7,
        native_conversation_id: "conversation-1".into(),
        payload_sha256: "a".repeat(64),
    };
    let plain = ConversationUpdate::RuntimeOutput {
        receipt: RuntimeOutputReceipt::new(source.clone(), ack.clone()),
        update: None,
    };
    assert_eq!(plain.delivery_receipt().unwrap().source, source);

    let root = IngressBudget::new(64 * 1024);
    let plan = |n| AllocationPlan::new("receipt unwrap fixture", &[n]).unwrap();
    let policy = IngressOwnershipPolicy::new(
        root.clone(),
        ClassBounds::new(64 * 1024, plan(8192), plan(8192)).unwrap(),
    )
    .unwrap();
    let admitted = ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::from_admitted(
        policy
            .reserve(IngressClass::Data, plan(4096))
            .unwrap()
            .initialize(|| ConversationUpdate::RuntimeOutput {
                receipt: RuntimeOutputReceipt::new(source.clone(), ack),
                update: Some(RuntimeOutputUpdate::new(
                    ConversationUpdate::SignInRequired {
                        url: "https://example.invalid/auth".into(),
                        code: None,
                        message: None,
                    },
                    true,
                )),
            }),
    ));
    let receipt = admitted
        .delivery_receipt()
        .expect("admitted retained runtime output keeps its receipt");
    assert_eq!(receipt.source, source);
    assert!(std::ptr::eq(receipt, admitted.delivery().receipt.unwrap()));

    let retained_sign_in = ConversationUpdate::RetainedEffect(RuntimeOutputUpdate::new(
        ConversationUpdate::SignInRequired {
            url: "https://example.invalid/auth".into(),
            code: Some("CODE".into()),
            message: None,
        },
        true,
    ));
    assert!(retained_sign_in.delivery_receipt().is_none());
    assert!(ConversationUpdate::Lost { frames: 1 }
        .delivery_receipt()
        .is_none());
    assert!(ConversationUpdate::SignInRequired {
        url: "https://example.invalid/auth".into(),
        code: None,
        message: None,
    }
    .delivery_receipt()
    .is_none());
}
