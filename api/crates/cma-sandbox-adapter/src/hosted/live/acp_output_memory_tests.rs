use super::*;

#[tokio::test]
async fn retained_identity_checks_queued_session_frames_before_activation() {
    use crate::hosted::live::acp::ingress::fixture::fixture;
    use crate::hosted::live::update_relay::UpdateRelay;
    use serde_json::json;

    let f = fixture();
    let (relay, effects) = UpdateRelay::capture_admitted(&f.policy).unwrap();
    let frame = f.retained(
        &json!({"method":"session/update","params":{"sessionId":"earlier"}}),
        1,
    );
    f.bridge.receive_output(&frame, &relay).await.unwrap();
    assert!(matches!(
        f.bridge.arm_output_activation("conversation").await,
        Err(AdapterError::Rejected(error))
            if error == "retained output changed the original conversation identity"
    ));
    assert!(f.bridge.output_observation().await.is_none());
    assert!(effects.take().unwrap().is_none());
}

#[tokio::test]
async fn retained_identity_does_not_classify_json_rpc_errors_as_session_frames() {
    use crate::hosted::live::acp::ingress::fixture::fixture;
    use crate::hosted::live::update_relay::UpdateRelay;
    use serde_json::json;

    let f = fixture();
    f.activate().await;
    let (relay, effects) = UpdateRelay::capture_admitted(&f.policy).unwrap();
    let frame = f.retained(
        &json!({"jsonrpc":"2.0","id":"unmatched","error":{"code":-32602,"message":"fixture"}}),
        1,
    );
    f.bridge.receive_output(&frame, &relay).await.unwrap();
    let delivery = effects.take().unwrap().unwrap();
    assert_eq!(delivery.delivery().receipt.unwrap().source.cursor, 1);
    assert!(delivery.delivery().effect.is_none());
}

#[tokio::test]
async fn retained_identity_delivers_an_exact_match_after_activation() {
    use crate::hosted::live::acp::ingress::fixture::fixture;
    use crate::hosted::live::update_relay::UpdateRelay;
    use serde_json::json;

    let f = fixture();
    let session = "synthetic-conversation";
    let (relay, effects) = UpdateRelay::capture_admitted(&f.policy).unwrap();
    let frame = f.retained(
        &json!({"method":"session/update","params":{"sessionId":session,
            "update":{"sessionUpdate":"agent_message_chunk",
                "content":{"type":"text","text":"synthetic output"}}}}),
        1,
    );
    f.bridge.receive_output(&frame, &relay).await.unwrap();
    assert!(effects.take().unwrap().is_none());
    f.bridge
        .activate_session(session.into(), &relay)
        .await
        .unwrap();
    f.bridge.activate_output(session, &relay).await.unwrap();
    let update = effects.take().unwrap().unwrap();
    let delivery = update.delivery();
    let receipt = delivery.receipt.unwrap();
    assert_eq!(receipt.source.cursor, 1);
    assert_eq!(receipt.source.native_conversation_id, session);
    assert!(delivery.effect.is_some());
}

#[tokio::test]
async fn retained_identity_refusals_log_only_scoped_diagnostics() {
    use crate::hosted::live::acp::ingress::fixture::fixture;
    use crate::hosted::live::update_relay::UpdateRelay;
    use serde_json::json;
    use std::io;
    use tracing::instrument::WithSubscriber;

    #[derive(Clone, Default)]
    struct Log(Arc<std::sync::Mutex<Vec<u8>>>);
    impl io::Write for Log {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    for (method, id, reason, boot_equal) in [
        (
            "session/update",
            Some(json!("CHILD_ID")),
            "different",
            Some(true),
        ),
        (
            "session/update",
            Some(json!("EARLIER_ID")),
            "different",
            Some(true),
        ),
        ("session/update", None, "missing", None),
        ("session/update", Some(json!(42)), "not_string", None),
        (
            "session/request_permission",
            Some(json!("FORK_ID")),
            "different",
            Some(true),
        ),
        ("session/request_permission", None, "missing", Some(true)),
        (
            "session/request_permission",
            Some(json!(null)),
            "not_string",
            None,
        ),
    ] {
        let f = fixture();
        f.activate_as("RECORDED_ID").await;
        f.bridge.output.as_ref().unwrap().lock().await.boot_equal = boot_equal;
        let (relay, effects) = UpdateRelay::capture_admitted(&f.policy).unwrap();
        let mut params = json!({
            "update": {"sessionUpdate":"agent_message_chunk",
                "content":{"type":"text","text":"PRIVATE_TEST_PAYLOAD"}},
            "toolCall": {"toolCallId":"PRIVATE_TOOL_ID", "title":"PRIVATE_TEST_PAYLOAD"},
            "options": []
        });
        if let Some(id) = id {
            params["sessionId"] = id;
        }
        let expected_kind = match (method, reason) {
            ("session/request_permission", _) => "request_permission",
            (_, "missing") => {
                params["update"]["sessionUpdate"] = json!("PRIVATE_EXTENSION");
                "other"
            }
            _ => "agent_message_chunk",
        };
        let wire = f.retained(
            &json!({"id":"PRIVATE_RPC_ID","method":method,"params":params}),
            1,
        );
        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        assert!(matches!(
            f.bridge.receive_output(&wire, &relay).with_subscriber(subscriber).await,
            Err(AdapterError::Rejected(error))
                if error == "retained output changed the original conversation identity"
        ));
        assert!(effects.take().unwrap().is_none());
        assert_eq!(f.bridge.output_observation().await.unwrap().latest(), 0);
        let record = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
        for field in [
            "retained output changed the original conversation identity".into(),
            format!("method=\"{method}\""),
            format!("session_id_state=\"{reason}\""),
            format!("update_kind=\"{expected_kind}\""),
            "earlier_session_match=\"unknown\"".into(),
            "child_session_match=\"unknown\"".into(),
            "stream_equal=true".into(),
            format!("boot_equal={boot_equal:?}"),
            "cursor=1".into(),
        ] {
            assert!(record.contains(&field), "missing {field}");
        }
        for value in [
            "CHILD_ID",
            "EARLIER_ID",
            "FORK_ID",
            "RECORDED_ID",
            "PRIVATE_",
            "00000000-0000-0000-0000-000000000001",
        ] {
            assert!(!record.contains(value), "diagnostic contained fixture data");
        }
    }
}

fn held(budget: &Arc<Semaphore>, bytes: usize) -> crate::Result<HeldOutput> {
    let storage = reserve(Some(budget), bytes, None)?;
    Ok(HeldOutput {
        cursor: 1,
        payload: vec![0; bytes],
        prepared: None,
        decoded: None,
        sign_in: None,
        observation: None,
        _storage: storage,
    })
}

#[test]
fn attachments_share_capacity_and_popped_values_keep_their_reservations() {
    let weight = NODE_BYTES + 123;
    let budget = Arc::new(Semaphore::new(weight * 3));
    let mut first = OutputQueue::new(true);
    let mut second = OutputQueue::new(true);
    first.push_back(held(&budget, 123).unwrap());
    second.push_back(held(&budget, 123).unwrap());
    second.push_back(held(&budget, 123).unwrap());
    assert_eq!(budget.available_permits(), 0);
    assert!(matches!(
        held(&budget, 123),
        Err(AdapterError::AtCapacity(_))
    ));
    let in_flight = first.pop_front().unwrap();
    drop(first);
    assert_eq!(budget.available_permits(), 0);
    drop(in_flight);
    assert_eq!(budget.available_permits(), weight);
    second.push_back(held(&budget, 123).unwrap());
    drop(second);
    assert_eq!(budget.available_permits(), weight * 3);
}

#[test]
fn empty_payloads_still_charge_queue_nodes_and_drain_to_baseline() {
    let budget = Arc::new(Semaphore::new(NODE_BYTES * 2));
    let mut queue = OutputQueue::new(true);
    for _ in 0..2 {
        queue.push_back(held(&budget, 0).unwrap());
    }
    assert!(matches!(held(&budget, 0), Err(AdapterError::AtCapacity(_))));
    drop(queue.pop_front());
    assert_eq!(budget.available_permits(), NODE_BYTES);
    drop(queue.pop_front());
    assert_eq!(budget.available_permits(), NODE_BYTES * 2);
    assert!(queue.pop_front().is_none());
}

#[test]
fn disabled_policy_uses_no_reservation_and_arithmetic_overflow_refuses() {
    assert!(process_budget(false).is_none());
    assert!(reserve(None, usize::MAX, None).unwrap().is_none());
    let budget = Arc::new(Semaphore::new(1024));
    assert!(matches!(
        reserve(Some(&budget), usize::MAX, None),
        Err(AdapterError::AtCapacity(_))
    ));
    assert_eq!(budget.available_permits(), 1024);
    assert!(Arc::ptr_eq(
        &process_budget(true).unwrap(),
        &process_budget(true).unwrap()
    ));
}

#[test]
fn one_maximal_retained_payload_keeps_its_full_storage_until_drop() {
    let bytes = crate::hosted::live::acp::MAX_FRAME_BYTES;
    let budget = Arc::new(Semaphore::new(bytes + NODE_BYTES));
    let value = held(&budget, bytes).unwrap();
    assert_eq!(value.payload.capacity(), bytes);
    assert_eq!(budget.available_permits(), 0);
    drop(value);
    assert_eq!(budget.available_permits(), bytes + NODE_BYTES);
}

#[tokio::test]
async fn foreign_metadata_gets_empty_receipts_without_observing_the_child_goal() {
    use crate::hosted::live::acp::ingress::fixture::fixture;
    use crate::hosted::live::update_relay::UpdateRelay;
    use sha2::{Digest, Sha256};

    for (queued, kind) in [
        (false, "session_info_update"),
        (false, "usage_update"),
        (true, "session_info_update"),
        (true, "usage_update"),
    ] {
        let f = fixture();
        let (relay, effects) = UpdateRelay::capture_admitted(&f.policy).unwrap();
        if !queued {
            f.activate_as("parent").await;
        }
        let bytes = f.retained(&metadata_frame("child", kind), 1);
        f.bridge.receive_output(&bytes, &relay).await.unwrap();
        if queued {
            assert!(effects.take().unwrap().is_none());
            f.bridge
                .activate_session("parent".into(), &relay)
                .await
                .unwrap();
            f.bridge.activate_output("parent", &relay).await.unwrap();
        }
        let update = effects.take().unwrap().unwrap();
        let delivery = update.delivery();
        let receipt = delivery.receipt.unwrap();
        assert_eq!(receipt.source.cursor, 1);
        assert_eq!(receipt.source.stream_id, f.stream.to_string());
        assert_eq!(receipt.source.native_conversation_id, "parent");
        assert_eq!(
            receipt.source.payload_sha256,
            format!("{:x}", Sha256::digest(&bytes[24..]))
        );
        assert!(delivery.effect.is_none());
        assert!(f.bridge.context_goal.lock().await.is_none());
        let parent = f.retained(&metadata_frame("parent", "session_info_update"), 2);
        f.bridge.receive_output(&parent, &relay).await.unwrap();
        let parent_update = effects.take().unwrap().unwrap();
        assert_eq!(parent_update.delivery().receipt.unwrap().source.cursor, 2);
        let goal = f.bridge.context_goal.lock().await;
        assert!(goal.as_ref().unwrap().is_safe_for("parent"));
        assert_eq!(f.bridge.output_observation().await.unwrap().latest(), 0);
        assert!(f.writes.lock().unwrap().is_empty());
    }
}

fn metadata_frame(session: &str, kind: &str) -> serde_json::Value {
    serde_json::json!({"jsonrpc":"2.0","method":"session/update",
        "params":{"sessionId":session,"update":{"sessionUpdate":kind,"_meta":{"goal":null}}}})
}

#[tokio::test]
async fn foreign_metadata_requires_every_wire_and_notification_condition() {
    use crate::hosted::live::acp::ingress::fixture::fixture;
    use crate::hosted::live::update_relay::UpdateRelay;
    use serde_json::{json, Value};

    for change in [
        "method",
        "id",
        "result",
        "error",
        "empty",
        "missing",
        "not_string",
        "control",
        "oversize",
        "kind",
        "stream",
        "zero",
        "gap",
    ] {
        let f = fixture();
        f.activate_as("parent").await;
        let (relay, effects) = UpdateRelay::capture_admitted(&f.policy).unwrap();
        let start = f.retained(&json!({}), 1);
        f.bridge.receive_output(&start, &relay).await.unwrap();
        let first = effects.take().unwrap().unwrap();
        assert_eq!(first.delivery().receipt.unwrap().source.cursor, 1);
        let mut frame = metadata_frame("child", "usage_update");
        match change {
            "method" => frame["method"] = json!("session/request_permission"),
            "id" => frame["id"] = Value::Null,
            "result" => frame["result"] = Value::Null,
            "error" => frame["error"] = Value::Null,
            "empty" => frame["params"]["sessionId"] = json!(""),
            "missing" => {
                frame["params"].as_object_mut().unwrap().remove("sessionId");
            }
            "not_string" => frame["params"]["sessionId"] = json!(3),
            "control" => frame["params"]["sessionId"] = json!("child\n"),
            "oversize" => frame["params"]["sessionId"] = json!("x".repeat(1025)),
            "kind" => frame["params"]["update"]["sessionUpdate"] = json!("plan"),
            _ => {}
        }
        let cursor = match change {
            "zero" => 0,
            "gap" => 3,
            _ => 2,
        };
        let mut bytes = f.retained(&frame, cursor);
        if change == "stream" {
            bytes[0] ^= 1;
        }
        let expected = match change {
            "stream" | "zero" | "gap" => "invalid retained runtime output position",
            _ => "retained output changed the original conversation identity",
        };
        assert!(
            matches!(
                f.bridge.receive_output(&bytes, &relay).await,
                Err(AdapterError::Rejected(reason)) if reason == expected
            ),
            "{change}"
        );
        assert!(effects.take().unwrap().is_none(), "{change}");
        assert_eq!(f.bridge.output_observation().await.unwrap().latest(), 0);
        assert!(f.writes.lock().unwrap().is_empty());
    }
}
