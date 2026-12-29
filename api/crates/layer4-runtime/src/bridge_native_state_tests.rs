use super::*;
use serde_json::json;

fn input(state: &mut NativeObservation, value: Value) {
    state.input(&serde_json::to_vec(&value).unwrap());
}
fn output(state: &mut NativeObservation, value: Value) {
    state.output(&serde_json::to_vec(&value).unwrap());
}
fn loaded() -> NativeObservation {
    let mut state = NativeObservation::default();
    input(
        &mut state,
        json!({"id":"load", "method":"session/load", "params":{"sessionId":"conversation"}}),
    );
    assert!(state.conversation_id.is_none());
    output(&mut state, json!({"id":"load", "result":{}}));
    assert_eq!(state.conversation_id.as_deref(), Some("conversation"));
    assert_eq!(state.native_state, Some(ConfirmedAgentState::Idle));
    state
}
fn working() -> (NativeObservation, String) {
    let mut state = loaded();
    let prompt = PromptIdentity::new("conversation", 1, 1)
        .as_str()
        .to_owned();
    input(
        &mut state,
        json!({"id":prompt, "method":"session/prompt", "params":{"sessionId":"conversation"}}),
    );
    assert_eq!(
        state.native_state,
        Some(ConfirmedAgentState::Working {
            prompt_id: prompt.clone()
        })
    );
    (state, prompt)
}
fn permission(call: Value) -> Value {
    json!({"id":call, "method":"session/request_permission", "params":{
        "sessionId":"conversation", "toolCall":{"toolCallId":"tool","title":"Permission"},
        "options":[{"optionId":"allow","name":"Allow","kind":"allow_once"}]
    }})
}

#[test]
fn open_requires_correlated_success_and_invalidates_previous_identity() {
    for method in ["session/load", "session/resume", "session/new"] {
        for result in [json!({}), json!({"sessionId":"conversation"})] {
            let mut state = loaded();
            input(
                &mut state,
                json!({"id":42,"method":method,"params":{"sessionId":"conversation"}}),
            );
            assert!(state.conversation_id.is_none());
            assert!(state.native_state.is_none());
            output(
                &mut state,
                json!({"id":41,"result":{"sessionId":"unrelated"}}),
            );
            assert!(state.conversation_id.is_none());
            output(&mut state, json!({"id":42,"result":result}));
            let succeeds = method != "session/new" || result.get("sessionId").is_some();
            assert_eq!(state.native_state.is_some(), succeeds);
            assert_eq!(state.conversation_id.is_some(), succeeds);
        }
    }
    for reply in [
        json!({"error":{"code":-32603,"message":"failed"}}),
        json!({"error":{},"result":{"sessionId":"conversation"}}),
        json!({"result":null}),
        json!({}),
        json!({"result":{"sessionId":"different"}}),
        json!({"result":{"sessionId":7}}),
    ] {
        let mut state = loaded();
        input(
            &mut state,
            json!({"id":"load", "method":"session/load", "params":{"sessionId":"conversation"}}),
        );
        let mut reply = reply;
        reply["id"] = json!("load");
        output(&mut state, reply);
        assert!(state.native_state.is_none());
        assert!(state.conversation_id.is_none());
    }
}

#[test]
fn unsolicited_duplicate_or_overlapping_open_responses_never_establish_identity() {
    let mut state = NativeObservation::default();
    output(
        &mut state,
        json!({"id":"unsolicited","result":{"sessionId":"conversation"}}),
    );
    assert!(state.conversation_id.is_none());
    for id in ["first", "second"] {
        input(
            &mut state,
            json!({"id":id,"method":"session/load","params":{"sessionId":"conversation"}}),
        );
    }
    for id in ["first", "second"] {
        output(&mut state, json!({"id":id,"result":{}}));
        assert!(state.conversation_id.is_none());
    }
    let (mut state, prompt) = working();
    output(
        &mut state,
        json!({"id":"load","result":{"sessionId":"different"}}),
    );
    assert_eq!(state.conversation_id.as_deref(), Some("conversation"));
    assert_eq!(
        state.native_state,
        Some(ConfirmedAgentState::Working { prompt_id: prompt })
    );
}

#[test]
fn only_the_exact_terminal_prompt_result_can_settle_work() {
    for unrelated in [
        json!({"id":"initialize","error":{"code":-32603,"message":"Already initialized"}}),
        json!({"id":"settings","result":{}}),
        json!({"id":71,"result":{"stopReason":"end_turn"}}),
        json!({"id":PromptIdentity::new("conversation",1,2).as_str(),"result":{"stopReason":"end_turn"}}),
        json!({"id":"native-call","method":"fs/read_text_file","params":{}}),
    ] {
        let (mut state, prompt) = working();
        output(&mut state, unrelated);
        assert_eq!(
            state.native_state,
            Some(ConfirmedAgentState::Working {
                prompt_id: prompt.clone()
            })
        );
        output(
            &mut state,
            json!({"id":prompt,"result":{"stopReason":"end_turn"}}),
        );
        assert_eq!(state.native_state, Some(ConfirmedAgentState::Idle));
    }
    for terminal in [
        json!({"result":{}}),
        json!({"error":{"code":-32603,"message":"failed"}}),
        json!({"result":{"stopReason":"unknown"}}),
    ] {
        let (mut state, prompt) = working();
        let mut terminal = terminal;
        terminal["id"] = json!(prompt);
        output(&mut state, terminal);
        assert!(state.native_state.is_none());
    }
}

#[test]
fn a_full_admission_history_never_evicts_or_declines_an_unknown_prompt() {
    let mut state = loaded();
    for turn in 1..=MAX_TRACKED_PROMPTS {
        assert!(state.decline_unwritten(PromptIdentity::new("conversation", 1, turn as u64)));
    }
    assert!(state.decline_unwritten(PromptIdentity::new("conversation", 1, 1)));
    let next = PromptIdentity::new("conversation", 1, MAX_TRACKED_PROMPTS as u64 + 1);
    assert!(!state.decline_unwritten(next.clone()));
    let frame = json!({"id":next.as_str(), "method":"session/prompt","params":{"sessionId":"conversation"}});
    assert!(state.input(&serde_json::to_vec(&frame).unwrap()));
    assert!(matches!(
        state.native_state,
        Some(ConfirmedAgentState::Working { .. })
    ));
}

#[test]
fn a_cancel_needs_the_matching_prompt_result_before_another_turn_can_be_observed() {
    for waiting in [false, true] {
        let (mut state, prompt) = working();
        if waiting {
            output(&mut state, permission(json!(71)));
        }
        let pending = state.native_state.clone();
        let cancel = json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"conversation"}});
        input(&mut state, cancel.clone());
        input(&mut state, cancel);
        let next = PromptIdentity::new("conversation", 1, 2)
            .as_str()
            .to_owned();
        output(
            &mut state,
            json!({"id":next,"result":{"stopReason":"cancelled"}}),
        );
        assert_eq!(state.native_state, pending);
        output(
            &mut state,
            json!({"id":prompt,"result":{"stopReason":"cancelled"}}),
        );
        assert_eq!(state.native_state, Some(ConfirmedAgentState::Idle));
        input(
            &mut state,
            json!({"id":next, "method":"session/prompt", "params":{"sessionId":"conversation"}}),
        );
        assert_eq!(
            state.native_state,
            Some(ConfirmedAgentState::Working { prompt_id: next })
        );
    }
}

#[test]
fn a_foreign_or_invalid_cancel_cannot_establish_idle_from_a_later_result() {
    for cancel in [
        json!({"method":"session/cancel","params":{"sessionId":"other"}}),
        json!({"method":"session/cancel","params":{}}),
        json!({"method":"session/cancel","id":"request","params":{"sessionId":"conversation"}}),
    ] {
        let (mut state, prompt) = working();
        input(&mut state, cancel);
        output(
            &mut state,
            json!({"id":prompt,"result":{"stopReason":"cancelled"}}),
        );
        assert!(state.native_state.is_none());
    }
}

#[test]
fn standard_permission_identity_survives_repeat_reply_and_cancellation() {
    for call in [json!(71), json!("permission")] {
        for answer in [
            json!({"outcome":"selected","optionId":"allow"}),
            json!({"outcome":"cancelled"}),
        ] {
            let (mut state, prompt) = working();
            let frame = permission(call.clone());
            let request: RequestPermissionRequest =
                serde_json::from_value(frame["params"].clone()).unwrap();
            let expected =
                cma_runtime_wire::hosted::acp_inbound::observed_permission_id(&request, &call)
                    .unwrap();
            for _ in 0..2 {
                output(&mut state, frame.clone());
                assert_eq!(
                    state.native_state,
                    Some(ConfirmedAgentState::WaitingApproval {
                        prompt_id: prompt.clone(),
                        approval_id: expected.clone()
                    })
                );
            }
            output(&mut state, json!({"id":"settings","result":{}}));
            input(
                &mut state,
                json!({"id":"unrelated","result":{"outcome":answer}}),
            );
            assert!(matches!(
                state.native_state,
                Some(ConfirmedAgentState::WaitingApproval { .. })
            ));
            input(&mut state, json!({"id":call,"result":{"outcome":answer}}));
            assert_eq!(
                state.native_state,
                Some(ConfirmedAgentState::Working {
                    prompt_id: prompt.clone()
                })
            );
            output(&mut state, frame);
            output(
                &mut state,
                json!({"id":prompt,"result":{"stopReason":"cancelled"}}),
            );
            assert_eq!(state.native_state, Some(ConfirmedAgentState::Idle));
        }
    }
}

#[test]
fn malformed_or_conflicting_permissions_and_uncertain_sessions_fail_closed() {
    for variant in 0..6 {
        let (mut state, _) = working();
        let mut frame = permission(json!(71));
        match variant {
            0 => frame["params"]["sessionId"] = json!("foreign"),
            1 => frame["id"] = Value::Null,
            2 => frame["params"]["options"] = json!([]),
            3 => {
                output(&mut state, permission(json!(70)));
            }
            4 => frame["params"] = json!({}),
            _ => frame["params"]["options"][0]["kind"] = json!("unknown"),
        }
        output(&mut state, frame);
        assert!(state.native_state.is_none(), "variant {variant}");
    }
    for answer in [
        json!({"error":{}}),
        json!({"result":{"outcome":{"outcome":"selected","optionId":"foreign"}}}),
    ] {
        let (mut state, _) = working();
        output(&mut state, permission(json!(71)));
        let mut answer = answer;
        answer["id"] = json!(71);
        input(&mut state, answer);
        assert!(state.native_state.is_none());
    }
    for method in ["session/close", "session/cancel"] {
        let mut state = loaded();
        input(
            &mut state,
            json!({"method":method,"params":{"sessionId":"conversation"}}),
        );
        assert!(state.conversation_id.is_none());
    }
    for inbound in [false, true] {
        let mut state = loaded();
        if inbound {
            state.input(b"invalid");
        } else {
            state.output(b"invalid");
        }
        assert!(state.native_state.is_none());
    }
}

#[test]
fn reloading_cannot_erase_work_or_uncertainty() {
    for waiting in [false, true] {
        let (mut state, _) = working();
        if waiting {
            output(&mut state, permission(json!(71)));
        }
        for _ in 0..2 {
            input(
                &mut state,
                json!({"id":"reload", "method":"session/load", "params":{"sessionId":"conversation"}}),
            );
            output(&mut state, json!({"id":"reload", "result":{}}));
            assert!(state.native_state.is_none());
            assert!(state.conversation_id.is_none());
        }
    }
}

#[cfg(unix)]
mod hosted_stop {
    use crate::bridge::tests::{finish_shell_fixture, TestDirectory};
    use crate::bridge::{publish, Bridge, STALE_TURN_SEAL_FLAG};
    use crate::manager_ownership::ManagerOwnership;
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        middleware::from_fn_with_state,
        Router,
    };
    use cma_runtime_wire::agent::AgentSlot;
    use cma_runtime_wire::agent_capacity_recovery::ConfirmedAgentState;
    use cma_runtime_wire::owner_protocol::{
        OwnerConfirmation, TransportOwner, OWNER_PROTOCOL_VERSION,
    };
    use cma_runtime_wire::runtime::RuntimeHandle;
    use cma_runtime_wire::stale_turn::StaleTurnTarget;
    use cma_runtime_wire::wire::v4::{
        BootstrapRuntimeResponse, OpenAgentCompleteResponse, BOOTSTRAP_RUNTIME_PATH,
        OPEN_AGENT_COMPLETE_PATH,
    };
    use serde::de::DeserializeOwned;
    use serde_json::{json, Value};
    use std::{net::SocketAddr, time::Duration};
    use tokio::{
        io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
        net::{TcpListener, TcpStream},
    };
    use tower::ServiceExt;

    const SLOT: &str = "agent-1";
    const HOME: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const FIRST_EPOCH: u64 = 7;

    async fn post<T: DeserializeOwned>(router: &Router, path: &str, token: &str, body: Value) -> T {
        let response = router
            .clone()
            .oneshot(
                Request::post(path)
                    .header("content-type", "application/json")
                    .header("x-cma-runtime-token", token)
                    .body(Body::from(serde_json::to_vec(&body).unwrap()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = response.status();
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(
            status,
            StatusCode::OK,
            "{path}: {}",
            String::from_utf8_lossy(&bytes)
        );
        serde_json::from_slice(&bytes).unwrap()
    }

    async fn confirm(owners: &ManagerOwnership, epoch: u64) {
        let owner = TransportOwner {
            protocol: OWNER_PROTOCOL_VERSION,
            agent_id: SLOT.into(),
            instance_id: format!("member-{epoch}"),
            epoch,
        };
        let nonce = owners.challenge(owner.clone()).await.unwrap().nonce;
        owners
            .confirm(OwnerConfirmation { owner, nonce })
            .await
            .unwrap();
    }

    async fn expect_line(stream: &mut BufReader<TcpStream>, expected: &str) {
        let mut line = String::new();
        assert_ne!(stream.read_line(&mut line).await.unwrap(), 0);
        assert_eq!(line.trim_end(), expected);
    }

    async fn publish_fence(bridge: &Bridge, target: &StaleTurnTarget, receipt: &str) {
        let fence = json!({"jsonrpc":"2.0","method":"cma/codex/turn-stop-fence","params":{
            "version":1, "threadId":target.conversation_id, "turnId":"turn", "listenerIncarnation":"listener",
            "dispatchSequence":1, "dispatchKey":target.prompt().as_str(), "receipt":receipt
        }});
        publish(
            serde_json::to_vec(&fence).unwrap(),
            &bridge.output,
            &bridge.pending,
            &bridge.retained_output,
            &bridge.observation,
            bridge.stale_turn.as_deref(),
        )
        .await;
    }

    async fn serve() {
        let coordination: SocketAddr = std::env::var("CMA_STALE_TURN_COORDINATION")
            .unwrap()
            .parse()
            .unwrap();
        assert!(coordination.ip().is_loopback());
        let mut control = BufReader::new(TcpStream::connect(coordination).await.unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        control
            .get_mut()
            .write_all(format!("{}\n", listener.local_addr().unwrap()).as_bytes())
            .await
            .unwrap();
        let mut token = String::new();
        assert_ne!(control.read_line(&mut token).await.unwrap(), 0);
        let token = token.trim_end();

        let root = TestDirectory::new();
        let mut config = root.retained_runtime_config();
        config.home_identity = Some(HOME.into());
        config.process_env.extend([
            (STALE_TURN_SEAL_FLAG.into(), "1".into()),
            ("CHRONO_CODEX_EXACT_TURN_STOP_V1".into(), "1".into()),
            ("CHRONO_CODEX_EXACT_TURN_SEAL_V1".into(), "1".into()),
        ]);
        let supervisor = crate::supervisor::Supervisor::start(
            config,
            crate::writer_fence::SupervisorBoundary::default(),
        )
        .await
        .unwrap();
        let auth = crate::control_auth::ControlAuth::from_token(token.to_owned()).unwrap();
        let router = crate::link::router(supervisor.clone())
            .layer(from_fn_with_state(auth, crate::control_auth::authenticate));
        let envelope = |workspace: Option<&str>, request| {
            json!({
                "authority_fence": 1, "request": request, "provenance": {
                    "originating_fence": 1, "workspace_id": workspace, "runtime": {
                        "sandbox_id": "sandbox-test", "generation": 1,
                        "home_identity": HOME, "boot_id": supervisor.boot_id(),
                    },
                },
            })
        };
        let boot: BootstrapRuntimeResponse = post(&router, BOOTSTRAP_RUNTIME_PATH, token, envelope(None, json!({
        "rt_op_id": "1".repeat(64), "credential": {"value":"fixture-only","custody_generation":1},
        "install":{"commands":[],"timeout_s":5,"total_timeout_s":10,"output_limit":1024},
        "default_workspace":{"workspace_id":"project-id","name":"project","source":{"type":"init"},"clone_depth":1},
    }))).await;
        let stops = root.path().join("stops.jsonl");
        let opened: OpenAgentCompleteResponse = post(&router, OPEN_AGENT_COMPLETE_PATH, token, envelope(Some("project-id"), json!({
        "rt_op_id": "2".repeat(64),
        "resources":{"agent_id":SLOT,"worktree":{"workspace":"project","name":SLOT},"base":boot.receipt.default_workspace.resolved_commit},
        "launch":{"program":"/bin/sh","args":["-c",r#"
while IFS= read -r request; do
    case "$request" in
        *stop-exact-turn*) printf '%s\n' "$request" >> "$0"; continue ;;
        *session/new*) result='{"sessionId":"conversation"}' ;;
        *) result='{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}' ;;
    esac
    id=$(printf '%s\n' "$request" | sed -nE 's/.*"id":[[:space:]]*("[^"]*"|[0-9]+).*/\1/p')
    printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#,stops]},
    }))).await;
        assert_eq!(opened.receipt.resources.agent_id.as_str(), SLOT);
        let bridge = supervisor.bridge(SLOT).await.unwrap();
        assert_eq!(bridge.select_output_acknowledgement(true), Ok(true));
        let target = StaleTurnTarget {
            sandbox_id: "sandbox-test".into(),
            slot: AgentSlot::new(SLOT),
            runtime: RuntimeHandle::new("agent-sandbox:claimed:sandbox-uid"),
            runtime_boot: supervisor.boot_id().into(),
            runtime_generation: 1,
            conversation_id: "conversation".into(),
            conversation_generation: 1,
            command_id: "command".into(),
            operation_sequence: 3,
            turn_sequence: 4,
            writer_epoch: FIRST_EPOCH,
            stream_id: Some(bridge.retained_output.stream_id().to_string()),
        };
        {
            let mut observation = bridge.observation.as_ref().unwrap().lock().await;
            observation.native_state = Some(ConfirmedAgentState::Working {
                prompt_id: target.prompt().as_str().to_owned(),
            });
            assert_eq!(
                observation.conversation_id.as_deref(),
                Some(target.conversation_id.as_str())
            );
        }
        confirm(&supervisor.manager_ownership, FIRST_EPOCH).await;
        control
            .get_mut()
            .write_all(format!("{}\n", serde_json::to_string(&target).unwrap()).as_bytes())
            .await
            .unwrap();
        let runtime = axum::serve(listener, router);
        let exchange = async {
            expect_line(&mut control, "handoff").await;
            let frame = loop {
                if let Ok(contents) = std::fs::read_to_string(&stops) {
                    if let Some(line) = contents.lines().next() {
                        break serde_json::from_str::<Value>(line).unwrap();
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            };
            assert_eq!(frame["method"], "cma/codex/stop-exact-turn");
            assert_eq!(frame["params"]["dispatchKey"], target.prompt().as_str());
            let receipt = frame["params"]["receipt"].as_str().unwrap();
            assert_eq!(receipt, "d".repeat(64));
            confirm(&supervisor.manager_ownership, FIRST_EPOCH + 1).await;
            publish_fence(&bridge, &target, &"e".repeat(64)).await;
            control.get_mut().write_all(b"handoff\n").await.unwrap();
            expect_line(&mut control, "seal").await;
            publish_fence(&bridge, &target, receipt).await;
            control.get_mut().write_all(b"sealed\n").await.unwrap();
            expect_line(&mut control, "verified").await;
            assert_eq!(std::fs::read_to_string(stops).unwrap().lines().count(), 1);
        };
        tokio::select! {
            result = runtime => panic!("runtime fixture stopped: {result:?}"),
            () = exchange => {}
        }
        finish_shell_fixture(&bridge).await;
    }

    #[tokio::test]
    #[ignore = "receiver subprocess for the hosted stale-turn Stop test"]
    async fn runtime_receiver() {
        tokio::time::timeout(Duration::from_secs(20), serve())
            .await
            .expect("bounded stale-turn receiver");
    }
}
