use super::*;
use serde_json::json;

fn foreign_approval() -> serde_json::Value {
    json!({
        "jsonrpc":"2.0", "id":"child-approval", "method":"session/request_permission",
        "params":{"sessionId":"child","toolCall":{"toolCallId":"tool","title":"Permission"},"options":[]}
    })
}

async fn assert_no_native_reply_or_ack(server: &mut ServerSocket) {
    while let Ok(Some(Ok(message))) =
        tokio::time::timeout(Duration::from_millis(50), server.next()).await
    {
        assert!(!matches!(message, Message::Binary(_)));
    }
}

#[tokio::test]
async fn quiet_reattach_before_initialize_reply_exits_without_reply_or_ack() {
    let (client, mut server) = socket_pair().await;
    reliable_ready(&mut server).await;
    let (updates, mut received) = mpsc::channel(8);
    let opening = tokio::spawn(Bridge::open_with_relay_policy(
        client,
        "agent-1",
        "/workspace".into(),
        (settings(None, false), None, (false, None)),
        Some("parent".into()),
        None,
        updates,
    ));
    let initialize = next_conversation(&mut server).await;
    assert_eq!(initialize["method"], "initialize");
    retained(&mut server, 1, foreign_approval()).await;
    // A peer that already received initialize can have an answer behind the
    // refused position. The opener must lose its waiter without a timeout.
    let result = tokio::time::timeout(Duration::from_secs(2), opening)
        .await
        .expect("the reader must drop the waiting reply")
        .unwrap();
    assert!(
        matches!(result, Err(AdapterError::Unavailable(message)) if message == "initialize lost its answer")
    );
    assert!(received.recv().await.is_none());
    assert_no_native_reply_or_ack(&mut server).await;
}

#[tokio::test]
async fn approval_queued_before_session_reply_refuses_to_publish_input() {
    let (client, mut server) = socket_pair().await;
    reliable_ready(&mut server).await;
    let (updates, mut received) = mpsc::channel(8);
    let opening = tokio::spawn(Bridge::open_with_relay_policy(
        client,
        "agent-1",
        "/workspace".into(),
        (settings(None, false), None, (false, None)),
        None,
        None,
        updates,
    ));
    let initialize = next_conversation(&mut server).await;
    assert_eq!(initialize["method"], "initialize");
    retained(
        &mut server,
        1,
        json!({"jsonrpc":"2.0","id":initialize["id"],"result":{}}),
    )
    .await;
    let session = next_conversation(&mut server).await;
    assert_eq!(session["method"], "session/new");
    retained(&mut server, 2, foreign_approval()).await;
    retained(
        &mut server,
        3,
        json!({"jsonrpc":"2.0","id":session["id"],"result":{"sessionId":"parent"}}),
    )
    .await;
    let result = tokio::time::timeout(Duration::from_secs(2), opening)
        .await
        .expect("session reply must finish startup validation")
        .unwrap();
    assert!(
        matches!(result, Err(AdapterError::Rejected(message)) if message == "retained output changed the original conversation identity")
    );
    assert!(received.recv().await.is_none());
    assert_no_native_reply_or_ack(&mut server).await;
}

#[tokio::test]
async fn matching_session_keeps_the_receipt_even_with_a_call_or_result_member() {
    use crate::hosted::live::acp::ingress::fixture::fixture;

    let f = fixture();
    f.activate_as("parent").await;
    let (relay, effects) =
        crate::hosted::live::update_relay::UpdateRelay::capture_admitted(&f.policy).unwrap();
    for (i, member) in ["id", "result"].into_iter().enumerate() {
        let mut frame =
            json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"parent"}});
        frame[member] = serde_json::Value::Null;
        let cursor = i as u64 + 1;
        f.bridge
            .receive_output(&f.retained(&frame, cursor), &relay)
            .await
            .unwrap();
        let update = effects.take().unwrap().unwrap();
        let delivery = update.delivery();
        assert_eq!(delivery.receipt.unwrap().source.cursor, cursor);
        assert!(delivery.effect.is_none());
    }
}

#[tokio::test]
async fn live_goal_seen_before_session_reply_keeps_its_veto() {
    let (client, mut server) = socket_pair().await;
    send_ready(&mut server, "agent-1").await;
    let (updates, _received) = mpsc::channel(8);
    let opening = tokio::spawn(Bridge::open_with_relay_policy(
        client,
        "agent-1",
        "/workspace".into(),
        (settings(None, false), None, (false, None)),
        None,
        None,
        updates,
    ));
    let initialize = next_conversation(&mut server).await;
    send_json(
        &mut server,
        json!({"jsonrpc":"2.0","id":initialize["id"],"result":{}}),
    )
    .await;
    let session = next_conversation(&mut server).await;
    assert_eq!(session["method"], "session/new");
    let mut notification = json!({
        "jsonrpc":"2.0","method":"session/update",
        "params":{"sessionId":"parent","update":{"sessionUpdate":"session_info_update",
            "_meta":{"goal":{"objective":"fixture"}}}}
    });
    send_json(&mut server, notification.clone()).await;
    send_json(
        &mut server,
        json!({"jsonrpc":"2.0","id":session["id"],"result":{"sessionId":"parent"}}),
    )
    .await;
    let opened = tokio::time::timeout(Duration::from_secs(2), opening)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let (relay, _) = crate::hosted::live::update_relay::UpdateRelay::capture();
    notification["params"]["update"]["_meta"]["goal"] = serde_json::Value::Null;
    opened
        .bridge
        .receive(&serde_json::to_vec(&notification).unwrap(), &relay)
        .await
        .unwrap();
    assert!(!opened
        .bridge
        .context_goal
        .lock()
        .await
        .as_ref()
        .unwrap()
        .is_safe_for("parent"));
    stop(opened).await;
}
