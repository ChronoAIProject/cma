use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, Mutex as AsyncMutex};

use crate::codex_proc::CodexProc;
use crate::jsonrpc::{parse_line, RpcError, RpcId, RpcMessage};
use crate::mcp::{build_session_config, create_mcp_server_config};
use crate::models::{fetch_managed_model_from_url, is_valid_managed_alias, parse_model_id};
use crate::open_completion::{binding_digest, canonical_json};
use crate::permissions::translate_permission_outcome;
use crate::projection::{
    build_file_change_diffs, history_title_update, parse_unified_diff, project_history_turns,
    project_notification, project_usage, TurnProjectionState,
};
use crate::prompt::{
    extract_turn_routing, is_valid_dispatch_key, is_valid_receipt, PromptOutputBuffer,
    StopCoordinator,
};
use crate::run_stdio;

struct MockCodexState {
    calls: Vec<(String, Value)>,
    loaded_threads: Vec<String>,
    thread_status: String,
    thread_listing: Option<Value>,
    account: Value,
    skills: Vec<Value>,
    model_provider: String,
    configured_model: String,
    base_url: Option<String>,
    stop_capability: Option<Value>,
    next_turn: u64,
    hold_turn: bool,
    hold_interrupt: bool,
    omit_interrupt_reply: bool,
    fail_turn: Option<String>,
    emit_pre_ack_delta: Option<String>,
    hold_name_set: Option<tokio::sync::watch::Receiver<bool>>,
    server_tx: Option<mpsc::UnboundedSender<String>>,
}

impl Default for MockCodexState {
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            loaded_threads: Vec::new(),
            thread_status: "idle".into(),
            thread_listing: None,
            account: Value::Null,
            skills: vec![json!({
                "name": "command-proof",
                "path": "/tmp/skills/command-proof/SKILL.md",
                "description": "Proof skill",
                "enabled": true
            })],
            model_provider: "cma".into(),
            configured_model: "gpt-6".into(),
            base_url: None,
            stop_capability: None,
            next_turn: 0,
            hold_turn: false,
            hold_interrupt: false,
            omit_interrupt_reply: false,
            fail_turn: None,
            emit_pre_ack_delta: None,
            hold_name_set: None,
            server_tx: None,
        }
    }
}

struct TestHarness {
    client_tx: mpsc::UnboundedSender<String>,
    client_frames: Arc<AsyncMutex<Vec<Value>>>,
    client_notify: Arc<tokio::sync::Notify>,
    mock: Arc<StdMutex<MockCodexState>>,
    next_id: i64,
}

#[tokio::test]
async fn retained_producer_forwards_metadata_for_uninstalled_and_closed_threads() {
    let mut h = TestHarness::start(StopCoordinator::new(false, false), Default::default()).await;
    h.call("initialize", json!({"protocolVersion":1})).await;
    let recorded = h.call("session/new", json!({"cwd":"/workspace"})).await["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let earlier = "22222222-2222-7222-8222-222222222222";
    let child = "33333333-3333-7333-8333-333333333333";

    h.call(
        "session/resume",
        json!({"sessionId":earlier,"cwd":"/workspace"}),
    )
    .await;
    assert!(h
        .codex_calls()
        .iter()
        .any(|(method, params)| method == "thread/resume" && params["threadId"] == earlier));
    h.call("session/close", json!({"sessionId":earlier})).await;
    assert_eq!(
        h.call_raw("session/fork", json!({"sessionId":recorded}))
            .await["error"]["code"],
        -32601
    );

    h.send_codex_notif(
        "item/agentMessage/delta",
        json!({"threadId":child,"turnId":"child-turn","delta":"unrouted child chunk"}),
    );
    h.send_codex_notif("thread/name/updated", json!({"threadName":"no thread"}));
    h.send_codex_notif(
        "thread/name/updated",
        json!({"threadId":42,"threadName":"wrong type"}),
    );
    for (thread, title) in [(child, "synthetic child title"), (earlier, "late title")] {
        h.send_codex_notif(
            "thread/name/updated",
            json!({"threadId":thread,"threadName":title}),
        );
        let frame = h
            .wait_for(|f| {
                f["method"] == "session/update"
                    && f["params"]["sessionId"] == thread
                    && f["params"]["update"]["title"] == title
            })
            .await;
        assert_ne!(frame["params"]["sessionId"], recorded);
    }
    for (method, params, pointer, value) in [
        (
            "thread/settings/updated",
            json!({"threadId":child,"threadSettings":{"cwd":"/synthetic"}}),
            "/_meta/cma/runtimeMetadata/workingDirectory",
            json!("/synthetic"),
        ),
        (
            "thread/goal/updated",
            json!({"threadId":child,"goal":{"objective":"fixture"}}),
            "/_meta/goal/objective",
            json!("fixture"),
        ),
        (
            "thread/goal/cleared",
            json!({"threadId":child}),
            "/_meta/goal",
            Value::Null,
        ),
        (
            "thread/tokenUsage/updated",
            json!({"threadId":child,"turnId":"child-turn","tokenUsage":{
                "total":{"inputTokens":2,"outputTokens":1},
                "last":{"inputTokens":2,"outputTokens":1,"totalTokens":3}
            }}),
            "/used",
            json!(3),
        ),
    ] {
        h.send_codex_notif(method, params);
        h.wait_for(|f| {
            f["method"] == "session/update"
                && f["params"]["sessionId"] == child
                && f["params"]["update"].pointer(pointer) == Some(&value)
        })
        .await;
    }
    let frames = h.client_frames.lock().await;
    assert!(frames
        .iter()
        .filter(|f| f["method"] == "session/update")
        .all(|f| f["params"]["sessionId"].is_string()
            && f["params"]["update"]["title"] != "no thread"
            && f["params"]["update"]["title"] != "wrong type"
            && f["params"]["update"]["content"]["text"] != "unrouted child chunk"));
}

#[tokio::test]
async fn retained_producer_keeps_active_parent_updates_and_child_metadata_distinct() {
    let mock = MockCodexState {
        hold_turn: true,
        emit_pre_ack_delta: Some("parent started".into()),
        ..Default::default()
    };
    let mut h = TestHarness::start(StopCoordinator::new(false, false), mock).await;
    h.call("initialize", json!({"protocolVersion":1})).await;
    let parent = h.call("session/new", json!({"cwd":"/workspace"})).await["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let child = "33333333-3333-7333-8333-333333333333";
    let prompt_id = json!("held-parent");
    h.send_raw(
        &json!({"jsonrpc":"2.0","id":prompt_id,"method":"session/prompt",
        "params":{"sessionId":parent,"prompt":[{"type":"text","text":"hold"}]}}),
    );
    h.wait_for(|f| f["params"]["update"]["content"]["text"] == "parent started")
        .await;

    h.send_codex_notif(
        "item/started",
        json!({"threadId":parent,"turnId":"turn-1",
        "item":{"type":"collabAgentToolCall","id":"spawn-tool","tool":"spawnAgent",
            "senderThreadId":parent,"receiverThreadIds":[child]}}),
    );
    h.send_codex_notif(
        "item/agentMessage/delta",
        json!({"threadId":child,
        "turnId":"turn-1","itemId":"child-message","delta":"child delta"}),
    );
    h.send_codex_notif(
        "thread/name/updated",
        json!({"threadId":child,
        "threadName":"child metadata"}),
    );
    h.send_codex_notif(
        "error",
        json!({"threadId":child,"turnId":"turn-1",
        "error":{"message":"child error"}}),
    );
    h.send_codex_notif(
        "item/agentMessage/delta",
        json!({"threadId":parent,
        "turnId":"turn-1","itemId":"parent-message","delta":"parent continued"}),
    );
    h.send_codex_notif(
        "turn/completed",
        json!({"threadId":parent,
        "turn":{"id":"turn-1","status":"completed"}}),
    );

    let reply = h.wait_for(|f| f["id"] == prompt_id).await;
    assert_eq!(reply["result"]["stopReason"], "end_turn");
    assert!(reply.get("method").is_none());
    let frames = h.client_frames.lock().await;
    let updates: Vec<_> = frames
        .iter()
        .filter(|f| f["method"] == "session/update")
        .collect();
    assert!(updates.iter().any(|f| f["params"]["sessionId"] == parent
        && f["params"]["update"]["toolCallId"] == "spawn-tool"));
    assert!(updates.iter().any(|f| f["params"]["sessionId"] == parent
        && f["params"]["update"]["content"]["text"] == "parent continued"));
    assert_eq!(
        updates
            .iter()
            .filter(|f| f["params"]["sessionId"] == child)
            .count(),
        1
    );
    assert!(updates
        .iter()
        .any(|f| f["params"]["sessionId"] == child
            && f["params"]["update"]["title"] == "child metadata"));
    assert!(!updates.iter().any(|f| matches!(
        f["params"]["update"]["content"]["text"].as_str(),
        Some("child delta" | "child error")
    )));
}

#[tokio::test]
async fn retained_producer_passes_foreign_approvals_and_refuses_missing_thread_ids() {
    let mut h = TestHarness::start(StopCoordinator::new(false, false), Default::default()).await;
    h.call("initialize", json!({"protocolVersion":1})).await;
    let recorded = h.call("session/new", json!({"cwd":"/workspace"})).await["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let thread = "44444444-4444-7444-8444-444444444444";
    for (id, method, item) in [
        (
            91,
            "item/commandExecution/requestApproval",
            "command-fixture",
        ),
        (92, "item/fileChange/requestApproval", "file-fixture"),
    ] {
        h.send_codex_request(id, method, json!({"threadId":thread,"itemId":item}));
        let request = h
            .wait_for(|f| {
                f["method"] == "session/request_permission"
                    && f["params"]["toolCall"]["toolCallId"] == item
            })
            .await;
        assert_eq!(request["params"]["sessionId"], thread);
        assert_ne!(request["params"]["sessionId"], recorded);
        h.send_raw(&json!({"jsonrpc":"2.0","id":request["id"],"result":{
            "outcome":{"outcome":"cancelled"}
        }}));
    }

    let (tx, mut sent) = mpsc::unbounded_channel();
    let peer = crate::jsonrpc::RpcPeer::new(tx);
    for params in [json!({}), json!({"threadId":42})] {
        let error = crate::permissions::handle_approval_request(
            &peer,
            "item/commandExecution/requestApproval",
            &params,
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, -32602);
        assert!(sent.try_recv().is_err());
    }
}

impl TestHarness {
    async fn start(stop: Arc<StopCoordinator>, initial: MockCodexState) -> Self {
        Self::start_with_defer(stop, initial, false).await
    }

    async fn start_with_defer(
        stop: Arc<StopCoordinator>,
        initial: MockCodexState,
        defer_empty_persist: bool,
    ) -> Self {
        let mock = Arc::new(StdMutex::new(initial));
        let (acp_in_w, acp_in_r) = tokio::io::duplex(256 * 1024);
        let (acp_out_w, acp_out_r) = tokio::io::duplex(256 * 1024);

        let mock_for_factory = Arc::clone(&mock);
        let factory = Box::new(move |on_notif, on_req, on_exit| {
            let (codex_in_w, codex_in_r) = tokio::io::duplex(256 * 1024);
            let (codex_out_w, codex_out_r) = tokio::io::duplex(256 * 1024);
            spawn_mock_codex(codex_in_r, codex_out_w, mock_for_factory);
            CodexProc::from_streams(codex_in_w, codex_out_r, on_notif, on_req, on_exit)
        });

        tokio::spawn(async move {
            run_stdio(
                acp_in_r,
                acp_out_w,
                stop,
                Some(factory),
                defer_empty_persist,
            )
            .await;
        });

        let (client_tx, mut client_rx) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            let mut writer = acp_in_w;
            while let Some(mut line) = client_rx.recv().await {
                if !line.ends_with('\n') {
                    line.push('\n');
                }
                if writer.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                let _ = writer.flush().await;
            }
        });

        let client_frames = Arc::new(AsyncMutex::new(Vec::new()));
        let client_notify = Arc::new(tokio::sync::Notify::new());
        let frames_reader = Arc::clone(&client_frames);
        let notify_reader = Arc::clone(&client_notify);
        tokio::spawn(async move {
            let mut lines = BufReader::new(acp_out_r).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if let Ok(val) = serde_json::from_str::<Value>(&line) {
                    frames_reader.lock().await.push(val);
                    notify_reader.notify_waiters();
                }
            }
        });

        Self {
            client_tx,
            client_frames,
            client_notify,
            mock,
            next_id: 0,
        }
    }

    fn send_raw(&self, frame: &Value) {
        let _ = self.client_tx.send(frame.to_string());
    }

    async fn call_raw(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = json!(self.next_id);
        self.call_with_id(id, method, params).await
    }

    async fn call_with_id(&self, id: Value, method: &str, params: Value) -> Value {
        self.send_raw(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        }));
        self.wait_for(|f| f.get("id") == Some(&id) && f.get("method").is_none())
            .await
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        let frame = self.call_raw(method, params).await;
        assert!(
            frame.get("error").is_none(),
            "unexpected error for {method}: {frame}"
        );
        frame.get("result").cloned().unwrap_or(Value::Null)
    }

    async fn wait_for(&self, predicate: impl Fn(&Value) -> bool) -> Value {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            {
                let frames = self.client_frames.lock().await;
                if let Some(found) = frames.iter().find(|f| predicate(f)) {
                    return found.clone();
                }
            }
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            assert!(!remaining.is_zero(), "timed out waiting for ACP frame");
            let _ = tokio::time::timeout(remaining, self.client_notify.notified()).await;
        }
    }

    fn send_codex_notif(&self, method: &str, params: Value) {
        let tx = self.mock.lock().unwrap().server_tx.clone().unwrap();
        let _ =
            tx.send(json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string());
    }

    fn send_codex_request(&self, id: i64, method: &str, params: Value) {
        let tx = self.mock.lock().unwrap().server_tx.clone().unwrap();
        let _ = tx.send(
            json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string(),
        );
    }

    fn codex_calls(&self) -> Vec<(String, Value)> {
        self.mock.lock().unwrap().calls.clone()
    }
}

fn spawn_mock_codex(
    reader: tokio::io::DuplexStream,
    mut writer: tokio::io::DuplexStream,
    state: Arc<StdMutex<MockCodexState>>,
) {
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    state.lock().unwrap().server_tx = Some(tx.clone());
    tokio::spawn(async move {
        while let Some(mut line) = rx.recv().await {
            if !line.ends_with('\n') {
                line.push('\n');
            }
            if writer.write_all(line.as_bytes()).await.is_err() {
                break;
            }
            let _ = writer.flush().await;
        }
    });

    tokio::spawn(async move {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(msg) = parse_line(&line) else {
                continue;
            };
            match msg {
                RpcMessage::Request { id, method, params } => {
                    let hold = {
                        let mut st = state.lock().unwrap();
                        st.calls.push((method.clone(), params.clone()));
                        if method == "thread/name/set" {
                            st.hold_name_set.clone()
                        } else {
                            None
                        }
                    };
                    if let Some(mut gate) = hold {
                        let tx_delayed = tx.clone();
                        let tid = params
                            .get("threadId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        let name = params
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        tokio::spawn(async move {
                            let _ = gate.wait_for(|released| *released).await;
                            let notif = json!({
                                "jsonrpc": "2.0",
                                "method": "thread/name/updated",
                                "params": { "threadId": tid, "threadName": name }
                            });
                            let _ = tx_delayed.send(notif.to_string());
                            let frame = json!({ "jsonrpc": "2.0", "id": id, "result": {} });
                            let _ = tx_delayed.send(frame.to_string());
                        });
                        continue;
                    }
                    let reply = handle_mock_codex_rpc(&state, &tx, &method, &params);
                    if method == "turn/interrupt" && state.lock().unwrap().omit_interrupt_reply {
                        continue;
                    }
                    let frame = match reply {
                        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                        Err(err) => json!({ "jsonrpc": "2.0", "id": id, "error": err }),
                    };
                    let _ = tx.send(frame.to_string());
                }
                RpcMessage::Response { id, result, error } => {
                    state.lock().unwrap().calls.push((
                        format!("response:{id:?}"),
                        json!({ "result": result, "error": error }),
                    ));
                }
                RpcMessage::Notification { method, params } => {
                    state.lock().unwrap().calls.push((method, params));
                }
            }
        }
    });
}

fn handle_mock_codex_rpc(
    state: &Arc<StdMutex<MockCodexState>>,
    tx: &mpsc::UnboundedSender<String>,
    method: &str,
    params: &Value,
) -> Result<Value, RpcError> {
    let mut st = state.lock().unwrap();
    match method {
        "initialize" => Ok(json!({ "userAgent": "mock-codex/0.165.0" })),
        "account/read" => Ok(json!({ "account": st.account })),
        "account/rateLimits/read" => {
            Ok(json!({ "rateLimits": { "primary": { "usedPercent": 5 } } }))
        }
        "account/login/start" => {
            if params.get("type").and_then(Value::as_str) == Some("chatgptAuthTokens") {
                st.account = json!({
                    "type": "chatgpt",
                    "email": "user@example.invalid",
                    "planType": "plus"
                });
                Ok(json!({ "type": "chatgptAuthTokens" }))
            } else {
                let tx_clone = tx.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    let _ = tx_clone.send(
                        json!({
                            "jsonrpc": "2.0",
                            "method": "account/login/completed",
                            "params": { "loginId": "login-1", "success": true }
                        })
                        .to_string(),
                    );
                });
                Ok(json!({
                    "type": "chatgptDeviceCode",
                    "loginId": "login-1",
                    "verificationUrl": "https://auth.example.invalid/device",
                    "userCode": "ABCD-1234"
                }))
            }
        }
        "model/list" => Ok(json!({
            "data": [{
                "id": "gpt-5.6-sol",
                "model": "gpt-5.6-sol",
                "displayName": "gpt-5.6-sol",
                "description": "Default fixture model",
                "isDefault": true,
                "defaultReasoningEffort": "high",
                "supportedReasoningEfforts": [
                    { "reasoningEffort": "low", "description": "low" },
                    { "reasoningEffort": "medium", "description": "medium" },
                    { "reasoningEffort": "high", "description": "high" }
                ],
                "inputModalities": ["text", "image"]
            }],
            "nextCursor": null
        })),
        "config/read" => {
            let mut providers = serde_json::Map::new();
            if let Some(url) = &st.base_url {
                providers.insert("cma".into(), json!({ "base_url": url }));
            }
            Ok(json!({
                "config": {
                    "model_provider": st.model_provider,
                    "model": st.configured_model,
                    "model_providers": providers
                }
            }))
        }
        "thread/start" => {
            let cwd = params
                .get("cwd")
                .and_then(Value::as_str)
                .unwrap_or("/workspace");
            let tid = "11111111-1111-7111-8111-111111111111";
            st.loaded_threads.push(tid.into());
            Ok(json!({
                "thread": { "id": tid, "cwd": cwd, "name": null, "preview": "" },
                "cwd": cwd,
                "model": st.configured_model,
                "reasoningEffort": "high",
                "approvalPolicy": "never",
                "sandbox": { "type": "dangerFullAccess" }
            }))
        }
        "thread/name/set" => Ok(json!({})),
        "thread/resume" => {
            let tid = params
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or("tid");
            let cwd = params
                .get("cwd")
                .and_then(Value::as_str)
                .unwrap_or("/workspace");
            if !st.loaded_threads.iter().any(|x| x == tid) {
                st.loaded_threads.push(tid.into());
            }
            Ok(json!({
                "thread": { "id": tid, "cwd": cwd, "name": "New Agent", "preview": "Initial prompt" },
                "cwd": cwd,
                "model": st.configured_model,
                "reasoningEffort": "high",
                "approvalPolicy": "never",
                "sandbox": { "type": "dangerFullAccess" }
            }))
        }
        "thread/read" => {
            let tid = params
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or("tid");
            let include_turns = params
                .get("includeTurns")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let turns = if include_turns {
                json!([{
                    "id": "turn-hist-1",
                    "status": "completed",
                    "items": [
                        { "id": "u1", "type": "userMessage", "content": [{ "type": "text", "text": "Hello\nworld" }] },
                        { "id": "r1", "type": "reasoning", "summary": ["Thinking step"] },
                        { "id": "a1", "type": "agentMessage", "text": "Historical answer" }
                    ]
                }])
            } else {
                json!([])
            };
            Ok(json!({
                "thread": {
                    "id": tid,
                    "cwd": "/workspace",
                    "name": "New Agent",
                    "preview": "Hello world",
                    "status": { "type": st.thread_status },
                    "turns": turns
                }
            }))
        }
        "thread/unsubscribe" => {
            let tid = params.get("threadId").and_then(Value::as_str).unwrap_or("");
            st.loaded_threads.retain(|x| x != tid);
            Ok(json!({}))
        }
        "thread/loaded/list" => Ok(json!({ "data": st.loaded_threads, "nextCursor": null })),
        "thread/list" => Ok(st.thread_listing.clone().unwrap_or_else(|| json!({
            "data": [{ "id": "11111111-1111-7111-8111-111111111111", "cwd": "/workspace", "name": "Demo", "updatedAt": 1700000000 }],
            "nextCursor": null
        }))),
        "skills/list" => Ok(json!({ "data": [{ "cwd": "/workspace", "skills": st.skills }] })),
        "mcpServerStatus/list" => {
            Ok(json!({ "data": [{ "name": "cma_access", "authStatus": "ready" }] }))
        }
        "thread/compact/start" => Ok(json!({})),
        "thread/goal/get" => Ok(json!({ "goal": null })),
        "thread/goal/set" => Ok(json!({
            "goal": {
                "objective": params.get("objective").cloned().unwrap_or(json!("Verify goal")),
                "status": params.get("status").cloned().unwrap_or(json!("active"))
            }
        })),
        "thread/goal/clear" => Ok(json!({})),
        "turn/stopCapability" => st
            .stop_capability
            .clone()
            .ok_or_else(|| RpcError::method_not_found("turn/stopCapability")),
        "turn/start" | "turn/startBound" => {
            st.next_turn += 1;
            let turn_id = format!("turn-{}", st.next_turn);
            let thread_id = params
                .get("threadId")
                .or_else(|| params.pointer("/turn/threadId"))
                .and_then(Value::as_str)
                .unwrap_or("tid")
                .to_owned();
            let hold = st.hold_turn;
            let fail = st.fail_turn.clone();
            if let Some(pre) = st.emit_pre_ack_delta.clone() {
                let _ = tx.send(
                    json!({
                        "jsonrpc": "2.0",
                        "method": "item/agentMessage/delta",
                        "params": { "threadId": thread_id, "turnId": turn_id, "itemId": "m-pre", "delta": pre }
                    })
                    .to_string(),
                );
            }
            if !hold {
                let tx_c = tx.clone();
                let tid_c = thread_id.clone();
                let turn_c = turn_id.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    if let Some(err_msg) = fail {
                        let _ = tx_c.send(
                            json!({
                                "jsonrpc": "2.0",
                                "method": "turn/completed",
                                "params": {
                                    "threadId": tid_c,
                                    "turn": { "id": turn_c, "status": "failed", "error": { "message": err_msg } }
                                }
                            })
                            .to_string(),
                        );
                    } else {
                        let _ = tx_c.send(
                            json!({
                                "jsonrpc": "2.0",
                                "method": "item/agentMessage/delta",
                                "params": { "threadId": tid_c, "turnId": turn_c, "itemId": "m-1", "delta": "Hello ACP" }
                            })
                            .to_string(),
                        );
                        let _ = tx_c.send(
                            json!({
                                "jsonrpc": "2.0",
                                "method": "turn/completed",
                                "params": { "threadId": tid_c, "turn": { "id": turn_c, "status": "completed" } }
                            })
                            .to_string(),
                        );
                    }
                });
            }
            Ok(json!({ "turn": { "id": turn_id, "status": "inProgress" } }))
        }
        "turn/interrupt" => {
            if st.hold_interrupt {
                return Ok(json!({}));
            }
            let tid = params
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or("tid")
                .to_owned();
            let turn_id = params
                .get("turnId")
                .and_then(Value::as_str)
                .unwrap_or("turn-1")
                .to_owned();
            let tx_c = tx.clone();
            tokio::spawn(async move {
                let _ = tx_c.send(
                    json!({
                        "jsonrpc": "2.0",
                        "method": "turn/completed",
                        "params": { "threadId": tid, "turn": { "id": turn_id, "status": "interrupted" } }
                    })
                    .to_string(),
                );
            });
            Ok(json!({}))
        }
        "turn/steer" => Ok(
            json!({ "turnId": params.get("expectedTurnId").cloned().unwrap_or(json!("turn-1")) }),
        ),
        "turn/stopAndSeal" => {
            let tid = params
                .get("threadId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let turn_id = params
                .get("turnId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let inc = params
                .get("listenerIncarnation")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let seq = params
                .get("dispatchSequence")
                .and_then(Value::as_u64)
                .unwrap_or(1);
            let tx_c = tx.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(15)).await;
                let _ = tx_c.send(
                    json!({
                        "jsonrpc": "2.0",
                        "method": "turn/stopFence",
                        "params": {
                            "status": "stoppedWithoutCanonical",
                            "threadId": tid,
                            "turnId": turn_id,
                            "listenerIncarnation": inc,
                            "dispatchSequence": seq
                        }
                    })
                    .to_string(),
                );
            });
            Ok(json!({ "status": "pending" }))
        }
        other => Err(RpcError::method_not_found(other)),
    }
}

#[path = "cancel_tests.rs"]
mod cancel_tests;

#[test]
fn jsonrpc_parser_distinguishes_frame_kinds_and_preserves_diagnostics() {
    let request = parse_line(r#"{"id":" 007 ","method":"session/prompt","params":[1],"error":0}"#);
    match request.unwrap() {
        RpcMessage::Request { id, method, params } => {
            assert_eq!(id, RpcId::Str(" 007 ".into()));
            assert_eq!(method, "session/prompt");
            assert_eq!(params, json!([1]));
        }
        frame => panic!("expected request, got {frame:?}"),
    }

    match parse_line(r#"{"id":null,"method":""}"#).unwrap() {
        RpcMessage::Notification { method, params } => {
            assert_eq!(method, "");
            assert_eq!(params, Value::Null);
        }
        frame => panic!("expected notification, got {frame:?}"),
    }

    match parse_line(r#"{"id":-7,"method":false,"result":null,"error":{"other":"synthetic"}}"#)
        .unwrap()
    {
        RpcMessage::Response { id, result, error } => {
            assert_eq!(id, RpcId::Int(-7));
            assert_eq!(result, Some(Value::Null));
            assert_eq!(
                serde_json::to_value(error.unwrap()).unwrap(),
                json!({
                    "code": -32603, "message": "Internal error",
                    "data": { "details": r#"{"other":"synthetic"}"# }
                })
            );
        }
        frame => panic!("expected response, got {frame:?}"),
    }

    match parse_line(
        r#"{"id":"e","error":{"code":-32602,"message":"Invalid params","data":{"details":"x"}}}"#,
    )
    .unwrap()
    {
        RpcMessage::Response { id, result, error } => {
            assert_eq!(id, RpcId::Str("e".into()));
            assert_eq!(result, None);
            assert_eq!(error, Some(RpcError::invalid_params("x")));
        }
        frame => panic!("expected response, got {frame:?}"),
    }

    match parse_line(r#"{"id":1,"result":true,"error":null}"#).unwrap() {
        RpcMessage::Response { id, result, error } => {
            assert_eq!(id, RpcId::Int(1));
            assert_eq!(result, Some(json!(true)));
            assert_eq!(error, None);
        }
        frame => panic!("expected response, got {frame:?}"),
    }

    for (line, expected_id) in [
        (r#"{"id":"  MiXé  ","method":"m"}"#, "  MiXé  "),
        (r#"{"id":"  MiXe\u0301  ","method":"m"}"#, "  MiXe\u{301}  "),
    ] {
        match parse_line(line).unwrap() {
            RpcMessage::Request { id, method, params } => {
                assert_eq!(id, RpcId::Str(expected_id.into()));
                assert_eq!(id.as_str(), Some(expected_id));
                assert_eq!(method, "m");
                assert_eq!(params, Value::Null);
            }
            frame => panic!("expected request, got {frame:?}"),
        }
    }

    for (line, details) in [
        (
            "{",
            "Invalid JSON-RPC frame: EOF while parsing an object at line 1 column 1",
        ),
        ("[]", "JSON-RPC frame must be an object"),
        ("null", "JSON-RPC frame must be an object"),
        ("123", "JSON-RPC frame must be an object"),
        (r#""text""#, "JSON-RPC frame must be an object"),
        (
            r#"{"id":true,"method":"session/prompt"}"#,
            "Invalid JSON-RPC id",
        ),
        (
            r#"{"id":false,"method":"session/prompt"}"#,
            "Invalid JSON-RPC id",
        ),
        (r#"{"id":0.0}"#, "Invalid JSON-RPC id"),
        (r#"{"id":1.5}"#, "Invalid JSON-RPC id"),
        (r#"{"id":9223372036854775808}"#, "Invalid JSON-RPC id"),
        (r#"{"id":-9223372036854775809}"#, "Invalid JSON-RPC id"),
        (
            r#"{"id":null,"method":123}"#,
            "JSON-RPC response missing id and method",
        ),
        (
            r#"{"ID":1,"METHOD":"x"}"#,
            "JSON-RPC response missing id and method",
        ),
        ("{}", "JSON-RPC response missing id and method"),
    ] {
        assert_eq!(
            serde_json::to_value(parse_line(line).unwrap_err()).unwrap(),
            json!({ "code": -32600, "message": "Invalid request", "data": { "details": details } })
        );
    }

    let surrogate_err = parse_line(r#"{"id":"\ud800","method":"x"}"#).unwrap_err();
    let surrogate = serde_json::to_value(surrogate_err).unwrap();
    assert_eq!(surrogate["code"], json!(-32600));
    assert_eq!(surrogate["message"], json!("Invalid request"));
    let details = surrogate["data"]["details"].as_str().unwrap();
    assert!(details.starts_with("Invalid JSON-RPC frame: "));
}

#[tokio::test(flavor = "current_thread")]
async fn open_completion_challenge_preserves_wire_values_and_refusal_order() {
    let mut h = TestHarness::start(
        StopCoordinator::new(false, false),
        MockCodexState::default(),
    )
    .await;
    let session_id = "synthetic-session";
    let digest = format!("v1:{}", "a".repeat(64));
    let minimum = "Aa09_-Aa09_-Aa09";
    let maximum = "Za0_-".repeat(25) + "EnD";
    let short = "a".repeat(15);
    let long = "a".repeat(129);
    let non_ascii = format!("{}é", "a".repeat(15));

    let current = h
        .call_with_id(
            json!(" 007 "),
            "cma/open-completion",
            json!({ "action": "current", "challenge": minimum }),
        )
        .await;
    assert_eq!(current["id"], json!(" 007 "));
    assert!(current.get("error").is_none());
    assert_eq!(current["result"]["challenge"], json!(minimum));
    assert_eq!(current["result"]["sessions"], json!([]));

    let read = h
        .call_with_id(
            json!(i64::MIN),
            "cma/open-completion",
            json!({
                "action": "read", "sessionId": session_id,
                "bindingDigest": digest, "challenge": maximum
            }),
        )
        .await;
    assert_eq!(
        read,
        json!({
            "jsonrpc": "2.0", "id": i64::MIN,
            "result": {
                "complete": false, "version": 1, "sessionId": session_id, "challenge": maximum
            }
        })
    );

    let mut refusals = vec![
        (
            json!({ "action": "unknown", "sessionId": "", "challenge": short }),
            "Invalid open-completion action",
        ),
        (
            json!({ "action": "READ", "sessionId": "", "challenge": short }),
            "Invalid open-completion action",
        ),
        (
            json!({ "action": "Current", "challenge": short }),
            "Invalid open-completion action",
        ),
        (
            json!({ "action": "SUPPORT", "challenge": short }),
            "Invalid open-completion action",
        ),
        (
            json!({ "action": 123, "sessionId": "", "challenge": short }),
            "Invalid open-completion action",
        ),
        (
            json!({ "action": null, "sessionId": "", "challenge": short }),
            "Invalid open-completion action",
        ),
        (
            json!({ "sessionId": "", "challenge": short }),
            "Invalid open-completion action",
        ),
        (
            json!({ "action": "read", "bindingDigest": digest, "challenge": short }),
            "Invalid sessionId",
        ),
        (
            json!({ "action": "read", "sessionId": 123, "challenge": short }),
            "Invalid sessionId",
        ),
        (
            json!({ "action": "read", "sessionId": null, "challenge": short }),
            "Invalid sessionId",
        ),
        (
            json!({ "action": "read", "sessionId": "", "challenge": short }),
            "Invalid sessionId",
        ),
        (
            json!({ "action": "read", "sessionId": "s".repeat(257), "challenge": short }),
            "Invalid sessionId",
        ),
        (
            json!({
                "action": "read",
                "sessionId": format!("{}é", "s".repeat(255)),
                "challenge": short
            }),
            "Invalid sessionId",
        ),
        (
            json!({
                "action": "read",
                "sessionId": format!("{}é", "s".repeat(254)),
                "challenge": short
            }),
            "Invalid bindingDigest",
        ),
        (
            json!({
                "action": "read",
                "sessionId": format!("{}e\u{301}", "s".repeat(254)),
                "challenge": short
            }),
            "Invalid sessionId",
        ),
        (
            json!({
                "action": "read",
                "sessionId": format!("{}e\u{301}", "s".repeat(253)),
                "challenge": short
            }),
            "Invalid bindingDigest",
        ),
        (
            json!({ "action": "read", "sessionId": session_id, "challenge": short }),
            "Invalid bindingDigest",
        ),
        (
            json!({
                "action": "read",
                "sessionId": session_id,
                "bindingDigest": 123,
                "challenge": short
            }),
            "Invalid bindingDigest",
        ),
        (
            json!({
                "action": "read",
                "sessionId": session_id,
                "bindingDigest": null,
                "challenge": short
            }),
            "Invalid bindingDigest",
        ),
        (
            json!({
                "action": "read",
                "sessionId": session_id,
                "bindingDigest": format!("V1:{}", "a".repeat(64)),
                "challenge": short
            }),
            "Invalid bindingDigest",
        ),
        (
            json!({
                "action": "read",
                "sessionId": session_id,
                "bindingDigest": format!("v1:{}", "A".repeat(64)),
                "challenge": short
            }),
            "Invalid bindingDigest",
        ),
        (
            json!({
                "action": "read",
                "sessionId": session_id,
                "bindingDigest": format!("v1:{}é", "a".repeat(62)),
                "challenge": short
            }),
            "Invalid bindingDigest",
        ),
        (
            json!({
                "action": "read",
                "sessionId": session_id,
                "bindingDigest": format!("v1:{}e\u{301}", "a".repeat(61)),
                "challenge": short
            }),
            "Invalid bindingDigest",
        ),
    ];
    for action in ["current", "read"] {
        for challenge in [
            None,
            Some(json!(16)),
            Some(json!(short)),
            Some(json!(long)),
            Some(json!(non_ascii)),
            Some(json!(format!("{}é", "a".repeat(14)))),
            Some(json!(format!("{}é", "a".repeat(126)))),
            Some(json!(format!("{}e\u{301}", "a".repeat(13)))),
            Some(json!(format!("{}e\u{301}", "a".repeat(125)))),
        ] {
            let mut params = json!({ "action": action });
            if action == "read" {
                params["sessionId"] = json!(session_id);
                params["bindingDigest"] = json!(digest);
            }
            if let Some(challenge) = challenge {
                params["challenge"] = challenge;
            }
            refusals.push((params, "Invalid challenge"));
        }
    }
    for (params, details) in refusals {
        let response = h.call_raw("cma/open-completion", params).await;
        assert_eq!(
            response,
            json!({
                "jsonrpc": "2.0", "id": h.next_id,
                "error": {
                    "code": -32602, "message": "Invalid params", "data": { "details": details }
                }
            })
        );
    }
    assert!(h.codex_calls().is_empty());
}

#[test]
fn open_completion_canonical_vectors_match_utf16_sha256_goldens() {
    let raw = include_str!("../../layer3-adapter/src/codex/open_completion_vectors.json");
    let vectors: Vec<Value> = serde_json::from_str(raw).unwrap();
    assert_eq!(vectors.len(), 11);
    for vec in vectors {
        let name = vec["name"].as_str().unwrap();
        let input = &vec["input"];
        let cwd = input["cwd"].as_str().unwrap();
        let servers = input
            .get("mcpServers")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let canonical = canonical_json(&json!({ "cwd": cwd, "mcpServers": servers })).unwrap();
        assert_eq!(
            canonical,
            vec["canonical"].as_str().unwrap(),
            "canonical mismatch on {name}"
        );
        let digest = binding_digest(cwd, &servers).unwrap();
        assert_eq!(
            digest,
            vec["bindingDigest"].as_str().unwrap(),
            "digest mismatch on {name}"
        );
    }
}

#[test]
fn mcp_config_marks_only_cma_access_required_and_maps_headers() {
    let access = create_mcp_server_config(&json!({
        "type": "http",
        "name": "cma_access",
        "url": "https://example.invalid/mcp",
        "headers": [{ "name": "Authorization", "value": "Bearer tok" }]
    }))
    .unwrap();
    assert_eq!(access["required"], json!(true));
    assert_eq!(access["http_headers"]["Authorization"], json!("Bearer tok"));

    let provider = create_mcp_server_config(&json!({
        "type": "http",
        "name": "cmaeg",
        "url": "http://127.0.0.1:9093/",
        "headers": []
    }))
    .unwrap();
    assert!(provider.get("required").is_none());
    assert!(provider.get("http_headers").is_none());

    let cfg = build_session_config(
        None,
        &[json!({
            "type": "http",
            "name": "cma_access",
            "url": "https://example.invalid/mcp",
            "headers": []
        })],
    )
    .unwrap();
    assert_eq!(cfg["mcp_servers"]["cma_access"]["required"], json!(true));
}

#[test]
fn projections_cover_commands_diffs_mcp_plans_usage_and_history() {
    let mut st = TurnProjectionState::default();
    let started = project_notification(
        "item/started",
        &json!({ "item": { "id": "cmd-1", "type": "commandExecution", "command": "printf hi" } }),
        &mut st,
    );
    assert_eq!(started[0]["sessionUpdate"], "tool_call");
    assert_eq!(started[0]["kind"], "execute");

    let completed = project_notification(
        "item/completed",
        &json!({ "item": { "id": "cmd-1", "type": "commandExecution", "status": "completed", "aggregatedOutput": "hi\n", "exitCode": 0 } }),
        &mut st,
    );
    assert_eq!(completed[0]["rawOutput"]["formatted_output"], "hi\n");
    assert_eq!(completed[0]["rawOutput"]["exit_code"], 0);

    let (old, new) = parse_unified_diff("--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n keep\n-old\n+new\n");
    assert_eq!(old.as_deref(), Some("keep\nold\n"));
    assert_eq!(new, "keep\nnew\n");

    let diffs = build_file_change_diffs(&json!({
        "changes": [{ "path": "/w/a.txt", "diff": "@@ -1 +1 @@\n-a\n+b\n" }]
    }));
    assert_eq!(diffs[0]["type"], "diff");
    assert_eq!(diffs[0]["oldText"], "a\n");
    assert_eq!(diffs[0]["newText"], "b\n");

    let mcp_done = project_notification(
        "item/completed",
        &json!({ "item": {
            "id": "mcp-1", "type": "mcpToolCall", "server": "cma_access", "tool": "describe_deliverable",
            "arguments": { "path": "/x" }, "status": "failed",
            "result": { "isError": true, "structuredContent": { "error": { "code": "not_accessible", "retryable": false } } }
        } }),
        &mut st,
    );
    assert_eq!(mcp_done[0]["status"], "failed");
    assert_eq!(mcp_done[0]["rawInput"]["server"], "cma_access");
    assert_eq!(mcp_done[0]["rawInput"]["tool"], "describe_deliverable");

    let plan = project_notification(
        "turn/plan/updated",
        &json!({ "plan": [{ "step": "Read", "status": "completed" }, { "step": "Write", "status": "inProgress" }] }),
        &mut st,
    );
    assert_eq!(
        plan[0]["entries"][0],
        json!({ "content": "Read", "status": "completed", "priority": "medium" })
    );
    assert_eq!(plan[0]["entries"][1]["status"], "in_progress");

    let usage = project_usage(&json!({
        "turnId": "t1",
        "tokenUsage": {
            "total": { "inputTokens": 0, "outputTokens": 0, "totalTokens": 50 },
            "last": { "inputTokens": 10, "outputTokens": 5, "totalTokens": 15 },
            "modelContextWindow": 128000
        }
    }))
    .unwrap();
    assert_eq!(
        usage["_meta"]["cma"]["usageSnapshot"]["countersReset"],
        true
    );
    assert_eq!(
        usage["_meta"]["cma"]["usageSnapshot"]["contextWindow"],
        128000
    );

    let history = project_history_turns(&json!({
        "turns": [{ "items": [
            { "type": "userMessage", "content": [{ "type": "text", "text": "Hi\nthere" }] },
            { "type": "agentMessage", "text": "Hello!" }
        ] }]
    }));
    assert_eq!(history.len(), 2);
    let title = history_title_update(&json!({
        "name": "New Agent",
        "turns": [{ "items": [{ "type": "userMessage", "content": [{ "type": "text", "text": "Hi\nthere" }] }] }]
    }))
    .unwrap();
    assert_eq!(
        title["_meta"]["cma"]["runtimeMetadata"]["descriptionSource"],
        "prompt_preview"
    );
    assert_eq!(
        title["_meta"]["cma"]["runtimeMetadata"]["descriptionInputPosition"],
        "first"
    );
}

#[test]
fn prompt_buffer_and_helpers_enforce_bounds_and_routing() {
    assert_eq!(parse_model_id("gpt-6[high]"), ("gpt-6", Some("high")));
    assert_eq!(parse_model_id("gpt-6"), ("gpt-6", None));
    assert!(is_valid_managed_alias("gpt-6.2-sol"));
    assert!(is_valid_managed_alias("codex-auto-review"));
    assert!(!is_valid_managed_alias("gpt-image-2"));
    assert!(is_valid_dispatch_key(&format!(
        "cma-prompt-v1-{}",
        "a".repeat(64)
    )));
    assert!(!is_valid_dispatch_key("cma-prompt-v1-short"));
    assert!(is_valid_receipt(&"d".repeat(64)));
    assert!(!is_valid_receipt(&"z".repeat(64)));
    assert_eq!(
        translate_permission_outcome(
            &json!({ "outcome": { "outcome": "selected", "optionId": "approved" } })
        ),
        "accept"
    );
    assert_eq!(
        translate_permission_outcome(
            &json!({ "outcome": { "outcome": "selected", "optionId": "approved_for_session" } })
        ),
        "acceptForSession"
    );
    assert_eq!(
        translate_permission_outcome(
            &json!({ "outcome": { "outcome": "selected", "optionId": "abort" } })
        ),
        "decline"
    );
    assert_eq!(
        translate_permission_outcome(&json!({ "outcome": { "outcome": "cancelled" } })),
        "cancel"
    );

    let mut buf = PromptOutputBuffer::new();
    let pre = crate::codex_proc::CodexNotification {
        method: "item/agentMessage/delta".into(),
        params: json!({ "threadId": "th-1", "turnId": "t-1", "delta": "early" }),
    };
    assert_eq!(
        extract_turn_routing(&pre.params).turn_id.as_deref(),
        Some("t-1")
    );
    assert!(buf.route(pre).is_empty());
    let wrong = crate::codex_proc::CodexNotification {
        method: "item/agentMessage/delta".into(),
        params: json!({ "threadId": "th-1", "turnId": "t-stale", "delta": "drop" }),
    };
    assert!(buf.route(wrong).is_empty());
    let drained = buf.bind("th-1", "t-1");
    assert_eq!(drained.len(), 1);
    assert_eq!(drained[0].params["delta"], "early");
}

#[tokio::test]
async fn lifecycle_list() {
    let initial = MockCodexState {
        thread_listing: Some(json!({
            "data": [
                {"id": "thread-a", "cwd": null, "name": null, "preview": "ignored", "updatedAt": 42},
                {"id": 23, "name": "omit"},
                {"id": "thread-b", "preview": "fallback"},
            ],
            "nextCursor": {"opaque": 19},
        })),
        ..Default::default()
    };
    let mut h = TestHarness::start(StopCoordinator::new(false, false), initial).await;
    h.call("initialize", json!({"protocolVersion": 1})).await;
    assert_eq!(
        h.call("session/list", json!({"cursor": "  onward  "}))
            .await,
        json!({
            "sessions": [
                {"sessionId": "thread-a", "cwd": null, "title": null, "updatedAt": 42},
                {"sessionId": "thread-b", "title": "fallback"},
            ],
            "nextCursor": {"opaque": 19},
        })
    );
    h.mock.lock().unwrap().thread_listing = Some(json!({"data": {}, "nextCursor": null}));
    assert_eq!(
        h.call("session/list", json!({"cursor": 9})).await,
        json!({"sessions": []})
    );
    assert_eq!(
        h.codex_calls()
            .into_iter()
            .filter(|(method, _)| method == "thread/list")
            .collect::<Vec<_>>(),
        [
            ("thread/list".to_owned(), json!({"cursor": "  onward  "})),
            ("thread/list".to_owned(), json!({})),
        ]
    );
}

#[tokio::test]
async fn repeat_initialize_and_session_lifecycle_match_wire_contract() {
    let mut h = TestHarness::start(
        StopCoordinator::new(false, false),
        MockCodexState::default(),
    )
    .await;
    let init = h
        .call(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": { "_meta": { "jetbrains": { "air": { "version": 1, "capabilities": ["sessionFailure"] } } } }
            }),
        )
        .await;
    assert_eq!(init["agentCapabilities"]["loadSession"], true);
    assert_eq!(init["agentCapabilities"]["mcpCapabilities"]["http"], true);

    let repeat = h
        .call_raw("initialize", json!({ "protocolVersion": 1 }))
        .await;
    assert_eq!(
        repeat["error"],
        json!({ "code": -32603, "message": "Internal error", "data": { "details": "Already initialized" } })
    );

    let tools = json!([{
        "type": "http", "name": "cma_access", "url": "http://127.0.0.1:9999/mcp",
        "headers": [{ "name": "Authorization", "value": "Bearer test-tok" }]
    }]);
    let created = h
        .call(
            "session/new",
            json!({ "cwd": "/workspace", "mcpServers": tools }),
        )
        .await;
    let sid = created["sessionId"].as_str().unwrap().to_owned();
    assert!(h
        .codex_calls()
        .iter()
        .any(|(m, p)| m == "thread/name/set" && p["name"] == "New Agent"));
    assert!(created["models"]["availableModels"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["modelId"] == "gpt-6[high]"));

    // Deferred available_commands_update strips logout and includes enabled $skill
    let cmds = h
        .wait_for(|f| {
            f.pointer("/params/update/sessionUpdate")
                .and_then(Value::as_str)
                == Some("available_commands_update")
        })
        .await;
    let names: Vec<&str> = cmds["params"]["update"]["availableCommands"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert!(names.contains(&"goal"));
    assert!(names.contains(&"$command-proof"));
    assert!(!names.contains(&"logout"));

    // Open completion receipt + current adoption
    let digest = binding_digest("/workspace", tools.as_array().unwrap()).unwrap();
    let challenge = "challenge_token_123456";
    let read = h
        .call(
            "cma/open-completion",
            json!({ "action": "read", "sessionId": sid, "bindingDigest": digest, "challenge": challenge }),
        )
        .await;
    assert_eq!(read["complete"], true);
    assert_eq!(read["bindingDigest"], digest);

    let current = h
        .call(
            "cma/open-completion",
            json!({ "action": "current", "challenge": challenge }),
        )
        .await;
    assert_eq!(current["sessions"].as_array().unwrap().len(), 1);

    // Idempotent double session/close retires open receipt & makes session missing
    h.call("session/close", json!({ "sessionId": sid })).await;
    h.call("session/close", json!({ "sessionId": sid })).await;
    let after_close = h
        .call(
            "cma/open-completion",
            json!({ "action": "read", "sessionId": sid, "bindingDigest": digest, "challenge": challenge }),
        )
        .await;
    assert_eq!(after_close["complete"], false);
    let missing = h
        .call_raw(
            "session/set_mode",
            json!({ "sessionId": sid, "modeId": "agent-full-access" }),
        )
        .await;
    assert_eq!(
        missing["error"],
        json!({ "code": -32603, "message": "Internal error", "data": { "details": format!("Session {sid} not found") } })
    );

    // Cold session/load replays history and succeeds with empty thread/loaded/list
    h.call(
        "session/load",
        json!({ "sessionId": sid, "cwd": "/workspace", "mcpServers": tools }),
    )
    .await;
    let replayed = h
        .wait_for(|f| {
            f.pointer("/params/update/content/text")
                .and_then(Value::as_str)
                == Some("Historical answer")
        })
        .await;
    assert_eq!(
        replayed["params"]["update"]["sessionUpdate"],
        "agent_message_chunk"
    );
    let cold_receipt = h
        .call(
            "cma/open-completion",
            json!({ "action": "read", "sessionId": sid, "bindingDigest": digest, "challenge": challenge }),
        )
        .await;
    assert_eq!(cold_receipt["complete"], true);

    // session/list
    let listed = h.call("session/list", json!({})).await;
    assert_eq!(listed["sessions"][0]["sessionId"], sid);
}

#[tokio::test]
async fn prompt_pre_ack_buffer_cancel_steer_failure_and_slash_commands() {
    let initial = MockCodexState {
        emit_pre_ack_delta: Some("pre-ack-chunk ".into()),
        ..Default::default()
    };
    let mut h = TestHarness::start(StopCoordinator::new(false, false), initial).await;
    h.call(
        "initialize",
        json!({ "protocolVersion": 1, "clientCapabilities": { "_meta": { "jetbrains": { "air": { "version": 1, "capabilities": ["sessionFailure"] } } } } }),
    )
    .await;
    let sid = h
        .call(
            "session/new",
            json!({ "cwd": "/workspace", "mcpServers": [] }),
        )
        .await["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();

    // Slash commands /status, /plan, /goal clear do not start turns
    h.call(
        "session/prompt",
        json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "/status" }] }),
    )
    .await;
    let status_frame = h
        .wait_for(|f| {
            f.pointer("/params/update/content/text")
                .and_then(Value::as_str)
                .is_some_and(|t| t.contains("**Model:**"))
        })
        .await;
    assert_eq!(
        status_frame["params"]["update"]["sessionUpdate"],
        "agent_message_chunk"
    );
    assert!(!h.codex_calls().iter().any(|(m, _)| m == "turn/start"));

    // Prompt with $skill and pre-ACK delta
    let done = h
        .call("session/prompt", json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "$command-proof run" }] }))
        .await;
    assert_eq!(done["stopReason"], "end_turn");
    h.wait_for(|f| {
        f.pointer("/params/update/content/text")
            .and_then(Value::as_str)
            == Some("pre-ack-chunk ")
    })
    .await;
    let turn_call = h
        .codex_calls()
        .into_iter()
        .find(|(m, _)| m == "turn/start")
        .unwrap();
    assert!(turn_call.1["input"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["type"] == "skill" && i["name"] == "command-proof"));

    // Held turn -> steer + cancel
    h.mock.lock().unwrap().hold_turn = true;
    h.mock.lock().unwrap().emit_pre_ack_delta = None;
    let prompt_id = json!("held-turn-1");
    h.send_raw(&json!({
        "jsonrpc": "2.0", "id": prompt_id, "method": "session/prompt",
        "params": { "sessionId": sid, "prompt": [{ "type": "text", "text": "hold" }] }
    }));
    tokio::time::sleep(Duration::from_millis(40)).await;
    let steer = h
        .call(
            "cma/steer",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "nudge" }] }),
        )
        .await;
    assert_eq!(steer, json!({ "injected": true, "sessionId": sid }));
    h.send_raw(
        &json!({ "jsonrpc": "2.0", "method": "session/cancel", "params": { "sessionId": sid } }),
    );
    let cancelled = h.wait_for(|f| f.get("id") == Some(&prompt_id)).await;
    assert_eq!(cancelled["result"]["stopReason"], "cancelled");

    // Failed turn reports jetbrains.air.sessionFailure
    {
        let mut st = h.mock.lock().unwrap();
        st.hold_turn = false;
        st.fail_turn = Some("unexpected status 402 Payment Required: insufficient_credits".into());
    }
    let failed = h
        .call(
            "session/prompt",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "trigger failure" }] }),
        )
        .await;
    assert_eq!(
        failed["_meta"]["jetbrains"]["air"]["sessionFailure"]["severity"],
        "error"
    );
    assert!(
        failed["_meta"]["jetbrains"]["air"]["sessionFailure"]["title"]
            .as_str()
            .unwrap()
            .contains("402 Payment Required")
    );
}

#[tokio::test]
async fn bound_dispatch_and_exact_turn_stop_fence_suppress_prompt_reply() {
    let initial = MockCodexState {
        stop_capability: Some(json!({
            "bindingVersion": 1,
            "sealVersion": 1,
            "listenerIncarnation": "incarnation-1"
        })),
        ..Default::default()
    };
    let mut h = TestHarness::start(StopCoordinator::new(true, true), initial).await;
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
        .as_str()
        .unwrap()
        .to_owned();

    let dispatch_key = format!("cma-prompt-v1-{}", "a".repeat(64));
    for id in [json!(7), json!("7"), json!(format!(" {dispatch_key} "))] {
        let ordinary = h
            .call_with_id(
                id.clone(),
                "session/prompt",
                json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "ordinary turn" }] }),
            )
            .await;
        assert_eq!(
            ordinary,
            json!({ "jsonrpc": "2.0", "id": id, "result": { "stopReason": "end_turn" } })
        );
    }
    let ordinary_calls = h.codex_calls();
    assert_eq!(
        ordinary_calls
            .iter()
            .filter(|(m, _)| m == "turn/start")
            .count(),
        3
    );
    assert!(ordinary_calls
        .iter()
        .all(|(m, _)| m != "turn/startBound" && m != "turn/stopCapability"));

    h.mock.lock().unwrap().hold_turn = true;
    let receipt = "d".repeat(64);
    h.send_raw(&json!({
        "jsonrpc": "2.0", "id": dispatch_key, "method": "session/prompt",
        "params": { "sessionId": sid, "prompt": [{ "type": "text", "text": "bound turn" }] }
    }));
    tokio::time::sleep(Duration::from_millis(40)).await;
    h.send_raw(&json!({
        "jsonrpc": "2.0", "method": "cma/codex/stop-exact-turn",
        "params": { "sessionId": sid, "dispatchKey": dispatch_key, "receipt": receipt }
    }));
    let fence = h
        .wait_for(|f| f.get("method").and_then(Value::as_str) == Some("cma/codex/turn-stop-fence"))
        .await;
    assert_eq!(fence["params"]["version"], 1);
    assert_eq!(fence["params"]["threadId"], sid);
    assert_eq!(fence["params"]["dispatchKey"], dispatch_key);
    assert_eq!(fence["params"]["dispatchSequence"], 1);
    assert_eq!(fence["params"]["receipt"], receipt);
    let calls = h.codex_calls();
    let (_, bound) = calls.iter().find(|(m, _)| m == "turn/startBound").unwrap();
    assert_eq!(bound["turn"]["threadId"], sid);
    assert_eq!(bound["dispatchKey"], dispatch_key);
    assert_eq!(bound["dispatchSequence"], 1);
    let frames = h.client_frames.lock().await;
    assert!(!frames
        .iter()
        .any(|f| f.get("id") == Some(&json!(dispatch_key))));
}

#[tokio::test]
async fn auth_warm_subscription_refresh_device_oauth_and_permissions() {
    let mut h = TestHarness::start(
        StopCoordinator::new(false, false),
        MockCodexState::default(),
    )
    .await;
    h.call(
        "initialize",
        json!({ "protocolVersion": 1, "clientCapabilities": {} }),
    )
    .await;

    // Warm mode blocks prompts until subscription credentials arrive
    let auth_id = json!(900);
    h.send_raw(&json!({ "jsonrpc": "2.0", "id": auth_id, "method": "cma/codex/authenticate", "params": {} }));
    let cred_req = h
        .wait_for(|f| f.get("method").and_then(Value::as_str) == Some("cma/codex/credentials"))
        .await;
    h.send_raw(&json!({ "jsonrpc": "2.0", "id": cred_req["id"], "result": { "mode": "warm" } }));
    let warm_res = h.wait_for(|f| f.get("id") == Some(&auth_id)).await;
    assert!(warm_res.get("error").is_none());
    assert_eq!(
        h.call("authentication/status", json!({})).await["type"],
        "unauthenticated"
    );
    let sid = h
        .call(
            "session/new",
            json!({ "cwd": "/workspace", "mcpServers": [] }),
        )
        .await["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let blocked = h
        .call_raw(
            "session/prompt",
            json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": "blocked" }] }),
        )
        .await;
    assert_eq!(blocked["error"]["code"], -32000);

    // Upgrade to subscription credentials + test server-initiated token refresh
    let auth_id2 = json!(901);
    h.send_raw(&json!({ "jsonrpc": "2.0", "id": auth_id2, "method": "cma/codex/authenticate", "params": {} }));
    let cred_req2 = h
        .wait_for(|f| {
            f.get("method").and_then(Value::as_str) == Some("cma/codex/credentials")
                && f["id"] != cred_req["id"]
        })
        .await;
    h.send_raw(&json!({
        "jsonrpc": "2.0", "id": cred_req2["id"],
        "result": { "mode": "subscription", "tokens": { "accessToken": "tok-1", "chatgptAccountId": "acct-1" } }
    }));
    let sub_res = h.wait_for(|f| f.get("id") == Some(&auth_id2)).await;
    assert!(sub_res.get("error").is_none());
    assert_eq!(
        h.call("authentication/status", json!({})).await["type"],
        "chat-gpt"
    );

    // Server-initiated token refresh
    h.send_codex_request(
        77,
        "account/chatgptAuthTokens/refresh",
        json!({ "previousAccountId": "acct-1" }),
    );
    let refresh_req = h
        .wait_for(|f| {
            f.get("method").and_then(Value::as_str) == Some("cma/codex/credentials")
                && f["params"]["forceRefresh"] == true
        })
        .await;
    h.send_raw(&json!({
        "jsonrpc": "2.0", "id": refresh_req["id"],
        "result": { "mode": "subscription", "tokens": { "accessToken": "tok-2", "chatgptAccountId": "acct-1" } }
    }));
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(h
        .codex_calls()
        .iter()
        .any(|(m, p)| m == "response:Int(77)" && p["result"]["accessToken"] == "tok-2"));

    // Permission request round-trip
    h.send_codex_request(
        88,
        "item/commandExecution/requestApproval",
        json!({ "threadId": sid, "itemId": "c-1", "command": "ls" }),
    );
    let perm_req = h
        .wait_for(|f| f.get("method").and_then(Value::as_str) == Some("session/request_permission"))
        .await;
    h.send_raw(&json!({
        "jsonrpc": "2.0", "id": perm_req["id"],
        "result": { "outcome": { "outcome": "selected", "optionId": "approved" } }
    }));
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert!(h
        .codex_calls()
        .iter()
        .any(|(m, p)| m == "response:Int(88)" && p["result"]["decision"] == "accept"));

    // Device-code authenticate -> elicitation/create -> account/login/completed
    let oauth_id = json!(902);
    h.send_raw(&json!({ "jsonrpc": "2.0", "id": oauth_id, "method": "authenticate", "params": { "methodId": "chatgpt-device-code" } }));
    let elicit = h
        .wait_for(|f| f.get("method").and_then(Value::as_str) == Some("elicitation/create"))
        .await;
    assert_eq!(elicit["params"]["userCode"], "ABCD-1234");
    h.send_raw(&json!({ "jsonrpc": "2.0", "id": elicit["id"], "result": { "action": "accept" } }));
    let oauth_done = h.wait_for(|f| f.get("id") == Some(&oauth_id)).await;
    assert!(oauth_done.get("error").is_none());
    assert!(
        h.codex_calls().iter().any(|(method, params)|
            method == "account/login/start" && params == &json!({"type":"chatgptDeviceCode"})
        )
    );
}

#[tokio::test]
async fn token_refresh_refuses_warm_and_foreign_account_replies() {
    let mut h = TestHarness::start(
        StopCoordinator::new(false, false),
        MockCodexState::default(),
    )
    .await;
    h.call(
        "initialize",
        json!({ "protocolVersion": 1, "clientCapabilities": {} }),
    )
    .await;

    let mut previous_request = None;
    for (id, result) in [
        (80, json!({"mode":"warm"})),
        (
            81,
            json!({"mode":"subscription","tokens":{"accessToken":"opaque","chatgptAccountId":"foreign"}}),
        ),
    ] {
        h.send_codex_request(
            id,
            "account/chatgptAuthTokens/refresh",
            json!({"previousAccountId":"retained"}),
        );
        let request = h
            .wait_for(|f| {
                f["method"] == "cma/codex/credentials" && f.get("id") != previous_request.as_ref()
            })
            .await;
        previous_request = request.get("id").cloned();
        assert_eq!(
            request["params"],
            json!({"forceRefresh":true,"previousAccountId":"retained"}),
        );
        h.send_raw(&json!({"jsonrpc":"2.0","id":request["id"],"result":result}));

        let lookup = format!("response:Int({id})");
        let response = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let Some((_, response)) = h
                    .codex_calls()
                    .into_iter()
                    .find(|(name, _)| name == &lookup)
                {
                    break response;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("expected native token-refresh refusal for request {id}"));
        assert_eq!(
            response,
            json!({"result":null,"error":{"code":-32000,"message":"Authentication required"}}),
        );
    }
}

mod instruction_file {
    use std::fs;
    use std::io;
    use std::path::PathBuf;
    use std::process::Command;

    use serde_json::json;

    use crate::instructions::write_atomic_private;
    use crate::jsonrpc::RpcError;

    struct TestHome(PathBuf);

    impl TestHome {
        fn path() -> PathBuf {
            std::env::temp_dir().join(format!("cma-instruction-test-{}", uuid::Uuid::new_v4()))
        }

        fn new() -> Self {
            let path = Self::path();
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestHome {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn assert_write_error(error: RpcError, cause: io::Error) {
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            json!({
                "code": -32603,
                "message": "Internal error",
                "data": { "details": format!("Failed to write Agent instructions: {cause}") }
            })
        );
    }

    #[test]
    fn creates_and_replaces_the_file_without_modifying_the_old_file() {
        let home = TestHome::new();
        let target = home.0.join("AGENTS.md");
        let original = home.0.join("original");
        let initial = b"initial\0contents\n";
        write_atomic_private(&home.0, &target, initial).unwrap();
        assert_eq!(fs::read(&target).unwrap().as_slice(), initial);
        fs::hard_link(&target, &original).unwrap();

        write_atomic_private(&home.0, &target, b"next\n").unwrap();
        assert_eq!(fs::read(&target).unwrap().as_slice(), b"next\n");
        assert_eq!(fs::read(&original).unwrap().as_slice(), initial);

        write_atomic_private(&home.0, &target, b"").unwrap();
        assert!(fs::read(&target).unwrap().is_empty());
        assert_eq!(fs::read_dir(&home.0).unwrap().count(), 2);
    }

    #[test]
    fn open_failure_preserves_the_existing_target_and_returns_the_os_error() {
        let home = TestHome::new();
        let absent_home = home.0.join("absent");
        let target = home.0.join("AGENTS.md");
        fs::write(&target, b"original\n").unwrap();
        let expected = fs::File::create_new(absent_home.join("probe")).unwrap_err();
        assert_eq!(expected.kind(), io::ErrorKind::NotFound);

        let error = write_atomic_private(&absent_home, &target, b"replacement\n").unwrap_err();

        assert_write_error(error, expected);
        assert_eq!(fs::read(&target).unwrap().as_slice(), b"original\n");
        assert_eq!(fs::read_dir(&home.0).unwrap().count(), 1);
    }

    #[test]
    fn rename_failure_cleans_up_the_temporary_file_and_returns_the_os_error() {
        let home = TestHome::new();
        let target = home.0.join("AGENTS.md");
        fs::create_dir(&target).unwrap();
        let sentinel = target.join("sentinel");
        fs::write(&sentinel, b"keep\n").unwrap();
        let probe = home.0.join("probe");
        fs::write(&probe, b"reference rename source\n").unwrap();
        let expected = fs::rename(&probe, &target).unwrap_err();

        let error = write_atomic_private(&home.0, &target, b"replacement\n").unwrap_err();

        assert_write_error(error, expected);
        assert_eq!(fs::read(&sentinel).unwrap().as_slice(), b"keep\n");
        assert_eq!(
            fs::read(&probe).unwrap().as_slice(),
            b"reference rename source\n"
        );
        assert_eq!(fs::read_dir(&home.0).unwrap().count(), 2);
    }

    #[test]
    fn unix_published_file_has_private_mode_subject_to_umask() {
        if std::env::consts::FAMILY != "unix" {
            return;
        }

        const CHILD_MASK: &str = "CMA_ACP_TEST_INSTRUCTION_MASK";
        if let Ok(mask) = std::env::var(CHILD_MASK) {
            assert!(matches!(mask.as_str(), "0000" | "0077" | "0400"));
            let home = std::env::current_dir().unwrap();
            assert!(home
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("cma-instruction-test-"));
            write_atomic_private(&home, &home.join(mask), b"private instructions\n").unwrap();
            return;
        }

        let path = TestHome::path();
        let setup = Command::new("/bin/sh")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .args(["-c", "umask 077 && mkdir \"$1\"", "instruction-test"])
            .arg(&path)
            .output()
            .unwrap();
        assert!(setup.status.success(), "could not create the test home");
        let home = TestHome(path);
        let executable = std::env::current_exe().unwrap();
        for (mask, expected) in [("0000", "0600"), ("0077", "0600"), ("0400", "0200")] {
            // umask applies to the child test process only.
            let child = Command::new("/bin/sh")
                .env_clear()
                .env(CHILD_MASK, mask)
                .current_dir(&home.0)
                .args([
                    "-c",
                    "umask \"$1\" && exec \"$2\" \"$3\" \"$4\"",
                    "instruction-test",
                    mask,
                ])
                .arg(&executable)
                .args([
                    "--exact",
                    "tests::instruction_file::unix_published_file_has_private_mode_subject_to_umask",
                ])
                .output()
                .unwrap();
            assert!(
                child.status.success(),
                "writer failed under umask {mask}\n{}\n{}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );

            let found = Command::new("/usr/bin/find")
                .env_clear()
                .arg(home.0.join(mask))
                .args(["-prune", "-perm", expected, "-print"])
                .output()
                .unwrap();
            assert!(
                found.status.success() && !found.stdout.is_empty(),
                "expected file mode {expected} under umask {mask}"
            );
        }
    }
}

#[tokio::test]
async fn managed_loopback_models_and_agent_instructions_atomic_update() {
    // Spin up a loopback /v1/models server
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = [0u8; 2048];
                let _ = sock.read(&mut buf).await;
                let body = r#"{"data":[{"id":"gpt-6.2-sol"},{"id":"gpt-6.2-astra"}]}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });

    let base_url = format!("http://127.0.0.1:{port}/v1");
    assert_eq!(
        fetch_managed_model_from_url(&base_url, "gpt-6.2-sol")
            .await
            .unwrap()
            .id,
        "gpt-6.2-sol"
    );
    assert!(
        fetch_managed_model_from_url("https://example.invalid/v1", "gpt-6.2-sol")
            .await
            .is_none()
    );
    assert!(fetch_managed_model_from_url(&base_url, "gpt-image-2")
        .await
        .is_none());

    let initial = MockCodexState {
        base_url: Some(base_url),
        ..Default::default()
    };
    let mut h = TestHarness::start(StopCoordinator::new(false, false), initial).await;
    h.call(
        "initialize",
        json!({ "protocolVersion": 1, "clientCapabilities": {} }),
    )
    .await;
    let tools = json!([{ "type": "http", "name": "cma_access", "url": "http://127.0.0.1:1/mcp", "headers": [] }]);
    let sid = h
        .call(
            "session/new",
            json!({ "cwd": "/workspace", "mcpServers": tools }),
        )
        .await["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();

    // Select managed loopback model + verify config option & mode
    h.call(
        "session/set_model",
        json!({ "sessionId": sid, "modelId": "gpt-6.2-sol[medium]" }),
    )
    .await;
    let cfg = h
        .call(
            "session/set_config_option",
            json!({ "sessionId": sid, "configId": "reasoning_effort", "value": "low" }),
        )
        .await;
    assert!(cfg["configOptions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["id"] == "reasoning_effort" && o["currentValue"] == "low"));
    h.call(
        "session/set_mode",
        json!({ "sessionId": sid, "modeId": "read-only" }),
    )
    .await;
    h.wait_for(|f| {
        f.pointer("/params/update/currentModeId")
            .and_then(Value::as_str)
            == Some("read-only")
    })
    .await;

    // cma/agent-instructions atomic 0o600 write + thread/unsubscribe + thread/resume
    let dir = std::env::temp_dir().join(format!("cma-codex-acp-inst-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    std::env::set_var("CODEX_HOME", &dir);
    assert_eq!(
        h.call("cma/agent-instructions", json!({ "action": "support" }))
            .await,
        json!({ "supported": true, "version": 1 })
    );
    let applied = h
        .call(
            "cma/agent-instructions",
            json!({ "action": "apply", "sessionId": sid, "systemPrompt": "Be concise." }),
        )
        .await;
    assert_eq!(applied["applied"], true);
    assert_eq!(
        std::fs::read_to_string(dir.join("AGENTS.md")).unwrap(),
        "Be concise."
    );
    let calls = h.codex_calls();
    assert!(calls.iter().any(|(m, _)| m == "thread/unsubscribe"));
    assert!(calls.iter().any(|(m, p)| m == "thread/resume"
        && p["config"]["mcp_servers"]["cma_access"]["required"] == true));

    // Reject oversized or NUL instructions
    let bad = h
        .call_raw(
            "cma/agent-instructions",
            json!({ "action": "apply", "sessionId": sid, "systemPrompt": "bad\0text" }),
        )
        .await;
    assert!(bad.get("error").is_some());

    // Idempotent replay with same prompt does not re-unsubscribe
    let before_unsubs = h
        .codex_calls()
        .iter()
        .filter(|(m, _)| m == "thread/unsubscribe")
        .count();
    let replay = h
        .call(
            "cma/agent-instructions",
            json!({ "action": "apply", "sessionId": sid, "systemPrompt": "Be concise." }),
        )
        .await;
    assert_eq!(replay["applied"], true);
    assert_eq!(
        h.codex_calls()
            .iter()
            .filter(|(m, _)| m == "thread/unsubscribe")
            .count(),
        before_unsubs
    );
    let _ = std::fs::remove_dir_all(&dir);

    // Silence unused imports warning if any
    let _ = (
        HashMap::<String, ()>::new(),
        VecDeque::<()>::new(),
        RpcId::Int(0),
    );
}

#[tokio::test]
async fn live_notifications_open_completion_retirement_and_slash_commands() {
    let initial = MockCodexState {
        loaded_threads: vec!["stale-thread".into()],
        ..Default::default()
    };
    let mut h = TestHarness::start(StopCoordinator::new(false, false), initial).await;
    h.call(
        "initialize",
        json!({ "protocolVersion": 1, "clientCapabilities": {} }),
    )
    .await;

    // session/resume with non-empty thread/loaded/list must NOT publish a fresh cold receipt
    let ch = "a".repeat(32);
    let tools = json!([{ "type": "http", "name": "cma_access", "url": "http://127.0.0.1:1/mcp", "headers": [] }]);
    h.call(
        "session/resume",
        json!({ "sessionId": "cold-blocked", "cwd": "/workspace", "mcpServers": tools }),
    )
    .await;
    let cur = h
        .call(
            "cma/open-completion",
            json!({ "action": "current", "challenge": ch }),
        )
        .await;
    assert_eq!(cur["sessions"], json!([]));

    // session/new produces a live receipt, then thread/closed retires it cleanly
    let sid = h
        .call(
            "session/new",
            json!({ "cwd": "/workspace", "mcpServers": tools }),
        )
        .await["sessionId"]
        .as_str()
        .unwrap()
        .to_owned();
    let cur_live = h
        .call(
            "cma/open-completion",
            json!({ "action": "current", "challenge": ch }),
        )
        .await;
    assert_eq!(cur_live["sessions"].as_array().unwrap().len(), 1);
    assert_eq!(cur_live["sessions"][0]["sessionId"], sid);

    // Live notifications: token usage, title update, and plan update
    h.send_codex_notif(
        "thread/tokenUsage/updated",
        json!({
            "threadId": sid,
            "turnId": "t-live",
            "tokenUsage": {
                "total": { "inputTokens": 40, "outputTokens": 12, "totalTokens": 52 },
                "last": { "inputTokens": 40, "outputTokens": 12, "totalTokens": 52 },
                "modelContextWindow": 200000
            }
        }),
    );
    h.wait_for(|f| {
        f.pointer("/params/update/sessionUpdate")
            .and_then(Value::as_str)
            == Some("usage_update")
    })
    .await;

    h.send_codex_notif(
        "thread/name/updated",
        json!({ "threadId": sid, "threadName": "Renamed Title" }),
    );
    h.wait_for(|f| {
        f.pointer("/params/update/title").and_then(Value::as_str) == Some("Renamed Title")
    })
    .await;

    // Slash commands: /goal set, /goal pause, /goal clear, /plan, /skills, /mcp, /compact
    for cmd in [
        "/goal ship v2",
        "/goal pause",
        "/goal clear",
        "/plan",
        "/skills",
        "/mcp",
        "/compact",
    ] {
        let res = h
            .call(
                "session/prompt",
                json!({ "sessionId": sid, "prompt": [{ "type": "text", "text": cmd }] }),
            )
            .await;
        assert_eq!(res["stopReason"], "end_turn", "slash command {cmd} failed");
    }

    // session/list projects thread list
    let listed = h.call("session/list", json!({})).await;
    assert!(listed["sessions"].is_array());

    // thread/closed retires open-completion receipt
    h.send_codex_notif("thread/closed", json!({ "threadId": sid }));
    tokio::time::sleep(Duration::from_millis(50)).await;
    let cur_after = h
        .call(
            "cma/open-completion",
            json!({ "action": "current", "challenge": ch }),
        )
        .await;
    assert_eq!(cur_after["sessions"], json!([]));
}

#[tokio::test]
async fn startup_fast_path_defers_persist_dedups_config_and_skips_sync_account_read() {
    let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
    let mock = MockCodexState {
        hold_name_set: Some(gate_rx),
        ..Default::default()
    };
    let mut h = TestHarness::start_with_defer(StopCoordinator::new(false, false), mock, true).await;

    h.call("initialize", json!({ "protocolVersion": 1 })).await;
    // initialize must not block on synchronous account/read.
    assert!(
        !h.codex_calls().iter().any(|(m, _)| m == "account/read"),
        "initialize should not synchronously call account/read"
    );

    let tools = json!([{
        "type": "http", "name": "cma_access", "url": "http://127.0.0.1:9999/mcp",
        "headers": [{ "name": "Authorization", "value": "Bearer fast-tok" }]
    }]);
    let created = h
        .call(
            "session/new",
            json!({ "cwd": "/workspace", "mcpServers": tools }),
        )
        .await;
    let sid = created["sessionId"].as_str().unwrap().to_owned();
    assert_eq!(created["_meta"]["cma"]["persistDeferred"], true);
    assert!(created["models"]["availableModels"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["modelId"] == "gpt-6[high]"));

    // Exactly one config/read on session/new (shared between open_completion and models).
    let cfg_reads = h
        .codex_calls()
        .iter()
        .filter(|(m, _)| m == "config/read")
        .count();
    assert_eq!(cfg_reads, 1, "expected a single shared config/read");

    let digest = binding_digest("/workspace", tools.as_array().unwrap()).unwrap();
    let oc = h
        .call(
            "cma/open-completion",
            json!({
                "action": "read",
                "sessionId": sid,
                "bindingDigest": digest,
                "challenge": "fast_path_challenge_01"
            }),
        )
        .await;
    assert_eq!(oc["complete"], true);

    // Wait for deferred available_commands_update and verify fresh session/new uses forceReload=false.
    h.wait_for(|f| {
        f.pointer("/params/update/sessionUpdate")
            .and_then(Value::as_str)
            == Some("available_commands_update")
    })
    .await;
    let skills_call = h
        .codex_calls()
        .into_iter()
        .find(|(m, _)| m == "skills/list")
        .expect("deferred skills/list call");
    assert_eq!(skills_call.1["forceReload"], false);

    // Trigger session/close while deferred thread/name/set is still blocked; unsubscribe must wait.
    let close_id = 777;
    h.send_raw(&json!({
        "jsonrpc": "2.0",
        "id": close_id,
        "method": "session/close",
        "params": { "sessionId": sid }
    }));
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(
        !h.codex_calls()
            .iter()
            .any(|(m, _)| m == "thread/unsubscribe"),
        "session/close must await deferred thread/name/set before thread/unsubscribe"
    );

    // Release thread/name/set -> close completes and placeholder "New Agent" title is suppressed.
    let _ = gate_tx.send(true);
    let close_reply = h.wait_for(|f| f.get("id") == Some(&json!(close_id))).await;
    assert_eq!(close_reply["result"], json!({}));
    assert!(h
        .codex_calls()
        .iter()
        .any(|(m, _)| m == "thread/unsubscribe"));
    let frames = h.client_frames.lock().await;
    assert!(
        !frames.iter().any(|f| {
            f.pointer("/params/update/sessionUpdate")
                .and_then(Value::as_str)
                == Some("session_info_update")
                && f.pointer("/params/update/title").and_then(Value::as_str) == Some("New Agent")
        }),
        "synthetic placeholder 'New Agent' title update must be suppressed"
    );
}

#[tokio::test]
async fn deferred_empty_persist_flushes_before_first_prompt_and_allows_real_title() {
    let (gate_tx, gate_rx) = tokio::sync::watch::channel(false);
    let mock = MockCodexState {
        hold_name_set: Some(gate_rx),
        ..Default::default()
    };
    let mut h = TestHarness::start_with_defer(StopCoordinator::new(false, false), mock, true).await;

    h.call("initialize", json!({ "protocolVersion": 1 })).await;
    let created = h
        .call(
            "session/new",
            json!({ "cwd": "/workspace", "mcpServers": [] }),
        )
        .await;
    let sid = created["sessionId"].as_str().unwrap().to_owned();
    assert_eq!(created["_meta"]["cma"]["persistDeferred"], true);

    // Start first prompt while deferred thread/name/set is still held: turn/start must wait.
    let prompt_id = 888;
    h.send_raw(&json!({
        "jsonrpc": "2.0",
        "id": prompt_id,
        "method": "session/prompt",
        "params": { "sessionId": sid, "prompt": [{ "type": "text", "text": "hello world" }] }
    }));
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert!(
        !h.codex_calls().iter().any(|(m, _)| m == "turn/start"),
        "session/prompt must await deferred thread/name/set before turn/start"
    );

    let _ = gate_tx.send(true);
    let reply = h.wait_for(|f| f.get("id") == Some(&json!(prompt_id))).await;
    assert_eq!(reply["result"]["stopReason"], "end_turn");

    // Subsequent real thread/name/updated notification still passes through.
    h.send_codex_notif(
        "thread/name/updated",
        json!({ "threadId": sid, "threadName": "Real Title" }),
    );
    h.wait_for(|f| f.pointer("/params/update/title").and_then(Value::as_str) == Some("Real Title"))
        .await;
}

#[tokio::test]
async fn startup_verify_session_resume_skips_model_list_history_and_deferred_metadata() {
    let mut h = TestHarness::start(
        StopCoordinator::new(false, false),
        MockCodexState::default(),
    )
    .await;
    let init = h
        .call(
            "initialize",
            json!({ "protocolVersion": 1, "clientCapabilities": {} }),
        )
        .await;
    assert_eq!(
        init["agentCapabilities"]["sessionCapabilities"]["resume"],
        json!({})
    );

    let resumed = h
        .call(
            "session/resume",
            json!({
                "sessionId": "retained-verify",
                "cwd": "/workspace",
                "mcpServers": [],
                "_meta": { "cma": { "startupVerify": true } }
            }),
        )
        .await;
    assert!(resumed.is_object());
    tokio::time::sleep(Duration::from_millis(40)).await;

    let calls = h.codex_calls();
    assert!(
        calls
            .iter()
            .any(|(m, p)| m == "thread/resume" && p["threadId"] == "retained-verify"),
        "startupVerify must still prove session validity via thread/resume"
    );
    for skipped in [
        "thread/read",
        "model/list",
        "account/read",
        "skills/list",
        "thread/goal/get",
    ] {
        assert!(
            !calls.iter().any(|(m, _)| m == skipped),
            "startupVerify session/resume must skip {skipped}"
        );
    }

    // On-demand configuration and model selection still work after startupVerify.
    let cfg = h
        .call(
            "session/set_config_option",
            json!({
                "sessionId": "retained-verify",
                "configId": "reasoning_effort",
                "value": "medium"
            }),
        )
        .await;
    assert!(cfg["configOptions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|o| o["id"] == "reasoning_effort" && o["currentValue"] == "medium"));
    h.call(
        "session/set_model",
        json!({ "sessionId": "retained-verify", "modelId": "gpt-5.6-sol[low]" }),
    )
    .await;
    assert!(h.codex_calls().iter().any(|(m, _)| m == "model/list"));
}

#[tokio::test]
async fn pipelined_initialize_and_startup_verify_session_resume_succeeds_and_uninitialized_refuses()
{
    let mut h = TestHarness::start(
        StopCoordinator::new(false, false),
        MockCodexState::default(),
    )
    .await;
    let refused = h
        .call_raw(
            "session/resume",
            json!({
                "sessionId": "before-init",
                "cwd": "/workspace",
                "mcpServers": [],
                "_meta": { "cma": { "startupVerify": true } }
            }),
        )
        .await;
    assert_eq!(
        refused["error"]["data"]["details"],
        "Bridge has not been initialized"
    );

    h.send_raw(&json!({
        "jsonrpc": "2.0",
        "id": "pipe-init",
        "method": "initialize",
        "params": { "protocolVersion": 1, "clientCapabilities": {} }
    }));
    h.send_raw(&json!({
        "jsonrpc": "2.0",
        "id": "pipe-resume",
        "method": "session/resume",
        "params": {
            "sessionId": "retained-pipelined",
            "cwd": "/workspace",
            "mcpServers": [],
            "_meta": { "cma": { "startupVerify": true } }
        }
    }));

    let init = h
        .wait_for(|f| f.get("id") == Some(&json!("pipe-init")) && f.get("method").is_none())
        .await;
    let resume = h
        .wait_for(|f| f.get("id") == Some(&json!("pipe-resume")) && f.get("method").is_none())
        .await;
    assert!(init.get("error").is_none(), "init error: {init}");
    assert!(resume.get("error").is_none(), "resume error: {resume}");
    assert!(resume["result"].is_object());
    assert!(h
        .codex_calls()
        .iter()
        .any(|(m, p)| m == "thread/resume" && p["threadId"] == "retained-pipelined"));
}

#[test]
fn rpc_frame_classification() {
    use crate::jsonrpc::{parse_line, RpcId, RpcMessage};

    let request = parse_line(r#"{"id":"007","method":"initialize"}"#).unwrap();
    assert!(
        matches!(request, RpcMessage::Request { id: RpcId::Str(id), method, params }
        if id == "007" && method == "initialize" && params == Value::Null)
    );

    let notification = parse_line(r#"{"id":null,"method":"session/cancel","params":42}"#).unwrap();
    assert!(
        matches!(notification, RpcMessage::Notification { method, params }
        if method == "session/cancel" && params == json!(42))
    );

    let response = parse_line(r#"{"id":7,"method":0,"result":null,"error":"detail"}"#).unwrap();
    assert!(
        matches!(response, RpcMessage::Response { id: RpcId::Int(7), result: Some(Value::Null), error: Some(error) }
        if error.code == -32603 && error.data == Some(json!({"details":"\"detail\""})))
    );

    for (frame, details) in [
        (r#"{"id":2.0,"method":"initialize"}"#, "Invalid JSON-RPC id"),
        (r#"{"id":null}"#, "JSON-RPC response missing id and method"),
        (r#"[]"#, "JSON-RPC frame must be an object"),
    ] {
        let error = parse_line(frame).unwrap_err();
        assert_eq!(error.code, -32600);
        assert_eq!(error.data, Some(json!({"details": details})));
    }
}
