use super::*;

async fn session(seal: bool) -> (TestHarness, Value) {
    let initial = MockCodexState {
        hold_turn: true,
        hold_interrupt: seal,
        stop_capability: seal.then(|| {
            json!({
                "bindingVersion": 1, "sealVersion": 1,
                "listenerIncarnation": "incarnation-1"
            })
        }),
        ..Default::default()
    };
    let mut h = TestHarness::start(StopCoordinator::new(seal, seal), initial).await;
    h.call(
        "initialize",
        json!({ "protocolVersion": 1, "clientCapabilities": {} }),
    )
    .await;
    let sid = h
        .call(
            "session/new",
            json!({ "cwd": "/workspace", "mcpServers": [] }),
        )
        .await["sessionId"]
        .clone();
    (h, sid)
}

fn prompt(h: &TestHarness, sid: &Value, key: &str) {
    h.send_raw(&json!({
        "jsonrpc": "2.0", "id": key, "method": "session/prompt",
        "params": {"sessionId": sid, "prompt": [{"type":"text","text":"test"}]}
    }));
}

fn exact_stop(h: &TestHarness, sid: &Value, key: &str) {
    h.send_raw(&json!({
        "jsonrpc": "2.0", "method": "cma/codex/stop-exact-turn",
        "params": {"sessionId": sid, "dispatchKey": key, "receipt": "a".repeat(64)}
    }));
}

fn cancel(h: &TestHarness, sid: &Value) {
    h.send_raw(&json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":sid}}));
}

async fn wait_calls(h: &TestHarness, method: &str, n: usize) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while calls(h, method) < n {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("missing {method} call"));
}

fn calls(h: &TestHarness, method: &str) -> usize {
    h.mock
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|(m, _)| m == method)
        .count()
}

#[tokio::test]
async fn cancel_before_prompt_ack_preserves_terminal_and_releases_the_next_prompt() {
    early_cancel(false).await;
}

#[tokio::test]
async fn early_cancel_releases_the_next_prompt_without_an_interrupt_reply() {
    early_cancel(true).await;
}

async fn early_cancel(omit_interrupt_reply: bool) {
    let (h, sid) = session(false).await;
    h.mock.lock().unwrap().omit_interrupt_reply = omit_interrupt_reply;
    prompt(&h, &sid, "one");
    cancel(&h, &sid);
    cancel(&h, &sid);
    let result = h.wait_for(|f| f["id"] == "one").await;
    assert_eq!(result["result"]["stopReason"], "cancelled");
    assert_eq!(calls(&h, "turn/interrupt"), 1);
    h.mock.lock().unwrap().hold_turn = false;
    prompt(&h, &sid, "two");
    assert_eq!(
        h.wait_for(|f| f["id"] == "two").await["result"]["stopReason"],
        "end_turn"
    );
}

#[tokio::test]
async fn bound_cancel_without_an_interrupt_reply_keeps_the_real_terminal() {
    let (h, sid) = session(false).await;
    {
        let mut mock = h.mock.lock().unwrap();
        mock.hold_interrupt = true;
        mock.omit_interrupt_reply = true;
        mock.emit_pre_ack_delta = Some("bound".into());
    }
    prompt(&h, &sid, "one");
    h.wait_for(|f| f["params"]["update"]["content"]["text"] == "bound")
        .await;
    cancel(&h, &sid);
    cancel(&h, &sid);
    wait_calls(&h, "turn/interrupt", 1).await;
    h.send_codex_notif(
        "turn/completed",
        json!({"threadId":sid,"turn":{"id":"turn-1","status":"completed"}}),
    );
    assert_eq!(
        h.wait_for(|f| f["id"] == "one").await["result"]["stopReason"],
        "end_turn"
    );
    assert_eq!(calls(&h, "turn/interrupt"), 1);
}

#[tokio::test]
async fn late_interrupt_reply_does_not_resolve_the_next_request() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let peer = crate::jsonrpc::RpcPeer::new(tx);
    peer.send_unobserved_request("turn/interrupt", json!({}))
        .unwrap();
    let request_id = |line: String| {
        let RpcMessage::Request { id, .. } = parse_line(&line).unwrap() else {
            panic!("expected request with id");
        };
        id
    };
    let reply = async {
        let interrupt = request_id(rx.recv().await.unwrap());
        let start = request_id(rx.recv().await.unwrap());
        assert_ne!(interrupt, start);
        assert!(!peer.resolve_response(interrupt, None, None).await);
        assert!(
            peer.resolve_response(start, Some(json!("next")), None)
                .await
        );
    };
    let (result, ()) = tokio::join!(peer.send_request("turn/start", json!({})), reply);
    assert_eq!(result.unwrap(), "next");
}

#[tokio::test]
async fn exact_stop_without_seal_uses_native_interrupt() {
    let (h, sid) = session(false).await;
    h.mock.lock().unwrap().emit_pre_ack_delta = Some("first turn bound".into());
    let key = format!("cma-prompt-v1-{}", "c".repeat(64));
    prompt(&h, &sid, &key);
    h.wait_for(|f| f["params"]["update"]["content"]["text"] == "first turn bound")
        .await;
    exact_stop(&h, &sid, &key);
    wait_calls(&h, "turn/interrupt", 1).await;
    let result = h.wait_for(|f| f["id"] == key).await;
    assert_eq!(result["result"]["stopReason"], "cancelled");
    assert_eq!(calls(&h, "turn/interrupt"), 1);
    assert_eq!(calls(&h, "turn/stopAndSeal"), 0);
    assert!(!h
        .client_frames
        .lock()
        .await
        .iter()
        .any(|f| f["method"] == "cma/codex/turn-stop-fence"));
}

#[tokio::test]
async fn exact_stop_ignores_replays_and_other_prompts() {
    let (h, sid) = session(false).await;
    let (release_ack, hold_ack) = tokio::sync::watch::channel(false);
    {
        let mut mock = h.mock.lock().unwrap();
        mock.hold_interrupt = true;
        mock.hold_turn_ack = Some(hold_ack);
    }
    let first = format!("cma-prompt-v1-{}", "a".repeat(64));
    let second = format!("cma-prompt-v1-{}", "b".repeat(64));

    prompt(&h, &sid, &first);
    wait_calls(&h, "turn/start", 1).await;
    exact_stop(&h, &sid, &second);
    exact_stop(&h, &sid, &first);
    exact_stop(&h, &sid, &first);
    let support = json!({"action": "support"});
    let barrier = h
        .call_with_id(json!(998), "cma/steer", support.clone())
        .await;
    assert_eq!(barrier["result"]["supported"], true);
    assert_eq!(calls(&h, "turn/interrupt"), 0);
    release_ack.send(true).unwrap();
    wait_calls(&h, "turn/interrupt", 1).await;
    h.send_codex_notif(
        "turn/completed",
        json!({"threadId":sid,"turn":{"id":"turn-1","status":"interrupted"}}),
    );
    assert_eq!(
        h.wait_for(|f| f["id"] == first).await["result"]["stopReason"],
        "cancelled"
    );

    h.mock.lock().unwrap().emit_pre_ack_delta = Some("second turn bound".into());
    prompt(&h, &sid, &second);
    h.wait_for(|f| f["params"]["update"]["content"]["text"] == "second turn bound")
        .await;
    exact_stop(&h, &sid, &first);
    // A request through the same input loop observes that the stale Stop has been read.
    let reply = h.call_with_id(json!(999), "cma/steer", support).await;
    assert_eq!(reply["result"]["supported"], true);
    h.send_codex_notif(
        "turn/completed",
        json!({"threadId":sid,"turn":{"id":"turn-2","status":"completed"}}),
    );
    assert_eq!(
        h.wait_for(|f| f["id"] == second).await["result"]["stopReason"],
        "end_turn"
    );
    let interruptions: Vec<_> = h
        .codex_calls()
        .into_iter()
        .filter(|(method, _)| method == "turn/interrupt")
        .map(|(_, params)| params)
        .collect();
    assert_eq!(interruptions, [json!({"threadId":sid,"turnId":"turn-1"})]);
    assert_eq!(calls(&h, "turn/stopAndSeal"), 0);
}

#[tokio::test]
async fn a_confirmed_cancel_keeps_exact_stop_available_and_scoped_to_its_turn() {
    let (h, sid) = session(true).await;
    let key = format!("cma-prompt-v1-{}", "a".repeat(64));
    let second = format!("cma-prompt-v1-{}", "b".repeat(64));
    let stop = json!({"jsonrpc":"2.0","method":"cma/codex/stop-exact-turn",
        "params":{"sessionId":sid,"dispatchKey":key,"receipt":"c".repeat(64)}});
    prompt(&h, &sid, &key);
    wait_calls(&h, "turn/startBound", 1).await;
    cancel(&h, &sid);
    wait_calls(&h, "turn/interrupt", 1).await;
    cancel(&h, &sid);
    h.send_raw(&stop);
    h.send_raw(&stop);
    let fence = h
        .wait_for(|f| f["method"] == "cma/codex/turn-stop-fence")
        .await;
    assert_eq!(fence["params"]["receipt"], "c".repeat(64));
    assert_eq!(fence["params"]["dispatchKey"], key);
    assert_eq!(fence["params"]["turnId"], "turn-1");
    prompt(&h, &sid, &second);
    wait_calls(&h, "turn/startBound", 2).await;
    h.send_raw(&stop);
    h.send_codex_notif(
        "turn/completed",
        json!({"threadId":sid,"turn":{"id":"turn-2","status":"completed"}}),
    );
    assert_eq!(
        h.wait_for(|f| f["id"] == second).await["result"]["stopReason"],
        "end_turn"
    );
    assert_eq!(calls(&h, "turn/interrupt"), 1);
    assert_eq!(calls(&h, "turn/stopAndSeal"), 1);
    assert!(!h.client_frames.lock().await.iter().any(|f| f["id"] == key));
}
