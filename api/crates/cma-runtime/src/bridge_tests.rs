use cma_runtime_wire::agent_capacity_recovery::{
    CapacityRecoveryRequest, ConfirmedAgentState, RetainedAgentTarget,
};
use cma_runtime_wire::runtime::RuntimeHandle;

use super::*;
use cma_runtime_wire::agent::AgentSlot;

#[cfg(unix)]
pub(in crate::bridge) struct TestDirectory(std::path::PathBuf);

#[cfg(unix)]
impl TestDirectory {
    pub(in crate::bridge) fn new() -> Self {
        let path = std::env::temp_dir().join(format!("cma-bridge-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    pub(in crate::bridge) fn path(&self) -> &std::path::Path {
        &self.0
    }

    pub(in crate::bridge) fn retained_runtime_config(&self) -> crate::config::RuntimeConfig {
        let root = self.0.canonicalize().unwrap();
        let transfer = root.join("transfer");
        let mut config = crate::config::RuntimeConfig::for_test(root.join("home"));
        config.checkpoint_root = transfer.join("cma-checkpoints");
        config
            .process_env
            .insert("TMPDIR".into(), transfer.to_str().unwrap().into());
        for directory in [&config.home, &config.state_root, &transfer] {
            std::fs::create_dir_all(directory).unwrap();
        }
        config
    }
}

#[cfg(unix)]
impl Drop for TestDirectory {
    fn drop(&mut self) {
        if self.0.exists() {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
}

fn launch() -> AgentLaunch {
    AgentLaunch {
        operation_id: "agent:test-agent:open:v1".into(),
        request_sha256: "a".repeat(64),
        agent_id: AgentSlot::new("test-agent"),
        cwd: "/tmp".into(),
        home: "/tmp".into(),
        program: "/bin/sh".into(),
        args: vec![
            "-c".into(),
            "while IFS= read -r line; do printf '%s\\n' \"$line\"; done".into(),
        ],
        env: BTreeMap::new(),
    }
}

fn recovery_request(challenge: &str, writer_fence: u64) -> CapacityRecoveryRequest {
    CapacityRecoveryRequest {
        operation_key: "agent:test-agent:open:v1".into(),
        target: RetainedAgentTarget {
            sandbox_id: "sandbox".into(),
            agent_id: "test-agent".into(),
            runtime: RuntimeHandle::new("runtime"),
            boot_id: "a".repeat(32),
            provision_generation: 1,
            home_identity: "a".repeat(43),
            conversation_id: "conversation".into(),
            conversation_generation: 1,
            original_open_operation: "agent:test-agent:open:v1".into(),
            original_open_sha256: "b".repeat(64),
            active_turn: None,
        },
        writer_fence,
        challenge: challenge.into(),
    }
}

#[tokio::test]
async fn separate_bridges_have_independent_streams() {
    let first = Bridge::start(&launch(), &BTreeMap::new()).unwrap();
    let second = Bridge::start(&launch(), &BTreeMap::new()).unwrap();
    let mut first_output = first.subscribe();
    let mut second_output = second.subscribe();
    assert!(first.send(b"one".to_vec()).await);
    assert!(second.send(b"two".to_vec()).await);
    assert_eq!(
        first_output.recv().await.unwrap(),
        Outbound::Frame(b"one".to_vec())
    );
    assert_eq!(
        second_output.recv().await.unwrap(),
        Outbound::Frame(b"two".to_vec())
    );
    finish_shell_fixture(&first).await;
    finish_shell_fixture(&second).await;
}

pub(in crate::bridge) async fn finish_shell_fixture(bridge: &Bridge) {
    bridge.seal_slot_ingress().await;
    tokio::time::timeout(Duration::from_secs(2), bridge.wait_reaped())
        .await
        .expect("fixture shell must exit on EOF")
        .unwrap();
}

#[tokio::test]
async fn sealing_slot_ingress_joins_the_writer_and_reaps_the_child() {
    let bridge = Bridge::start(&launch(), &BTreeMap::new()).unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(20), bridge.wait_reaped())
            .await
            .is_err()
    );
    tokio::join!(bridge.seal_slot_ingress(), bridge.seal_slot_ingress());
    assert!(!bridge.send(b"after seal".to_vec()).await);
    tokio::time::timeout(Duration::from_secs(2), bridge.wait_reaped())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(bridge.wait_reaped().await, Ok(()));
}

#[cfg(unix)]
#[tokio::test]
async fn verified_startup_correlates_the_native_reply_without_recording_control_frames() {
    let mut launch = launch();
    launch.args[1] = r#"
while IFS= read -r line; do
    case "$line" in
        *'"method":"initialize"'*)
            printf '%s\n' '{"jsonrpc":"2.0","id":"cma-runtime-initialize","result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true}}}'
            ;;
        *'"method":"session/new"'*)
            test "$OPEN" = new || exit 10
            printf '%s\n' '{"jsonrpc":"2.0","id":"cma-runtime-session","result":{"sessionId":"retained"}}'
            ;;
        *'"method":"session/load"'*'"sessionId":"retained"'*)
            test "$OPEN" != new || exit 11
            printf '%s\n' "$LOAD_REPLY"
            ;;
        *) exit 12 ;;
    esac
done
"#
    .into();
    let retained = ConversationId::new("retained");
    for (mode, result, succeeds) in [
        ("new", "null", true),
        ("load", "{}", true),
        ("load", r#"{"sessionId":"different"}"#, false),
    ] {
        let reply = format!(r#"{{"jsonrpc":"2.0","id":"cma-runtime-session","result":{result}}}"#);
        let env = BTreeMap::from([("OPEN".into(), mode.into()), ("LOAD_REPLY".into(), reply)]);
        let bridge = Bridge::start_contained(&launch, &env, true, None).unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let startup = if mode == "new" {
            StartupConversation::New
        } else {
            StartupConversation::Load(&retained)
        };
        let verified = bridge.verify_startup(&launch.cwd, startup, deadline).await;
        if succeeds {
            assert_eq!(verified.unwrap(), retained);
            let observed = bridge.observation.as_ref().unwrap().lock().await;
            assert_eq!(observed.conversation_id.as_deref(), Some("retained"));
        } else {
            assert_eq!(
                verified.unwrap_err().kind(),
                std::io::ErrorKind::InvalidData
            );
        }
        assert!(bridge
            .retained_output
            .snapshot(0)
            .await
            .unwrap()
            .frames
            .is_empty());
        assert_eq!(
            bridge
                .verify_startup(&launch.cwd, StartupConversation::New, deadline)
                .await
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::AlreadyExists
        );
        bridge.terminate().await.unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn verified_startup_uses_session_resume_with_startup_verify_meta_when_supported() {
    let mut launch = launch();
    launch.args[1] = r#"
while IFS= read -r line; do
    case "$line" in
        *'"method":"initialize"'*)
            printf '%s\n' '{"jsonrpc":"2.0","id":"cma-runtime-initialize","result":{"protocolVersion":1,"agentCapabilities":{"loadSession":true,"sessionCapabilities":{"resume":{}}}}}'
            ;;
        *'"method":"session/resume"'*)
            case "$line" in
                *'"sessionId":"retained"'*) ;;
                *) exit 10 ;;
            esac
            case "$line" in
                *'"_meta":{"cma":{"startupVerify":true}}'*) ;;
                *) exit 11 ;;
            esac
            printf '%s\n' '{"jsonrpc":"2.0","id":"cma-runtime-session","result":{}}'
            ;;
        *) exit 12 ;;
    esac
done
"#
    .into();
    let retained = ConversationId::new("retained");
    let bridge = Bridge::start_contained(&launch, &BTreeMap::new(), true, None).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let verified = bridge
        .verify_startup(&launch.cwd, StartupConversation::Load(&retained), deadline)
        .await
        .unwrap();
    assert_eq!(verified, retained);
    {
        let observed = bridge.observation.as_ref().unwrap().lock().await;
        assert_eq!(observed.conversation_id.as_deref(), Some("retained"));
        assert_eq!(observed.native_state, Some(ConfirmedAgentState::Idle));
    }
    bridge.terminate().await.unwrap();
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn bridge_places_the_child_before_exec_and_refuses_a_failed_placement() {
    let directory = TestDirectory::new();
    let placement = directory.path().join("placement");
    let mut launch = launch();
    launch.cwd = directory.path().to_str().unwrap().into();
    launch.args[1] =
        "IFS= read -r placed < placement && test \"$placed\" = 0 && : > started".into();
    let readonly = File::open({
        std::fs::write(&placement, b"").unwrap();
        &placement
    })
    .unwrap();
    assert!(Bridge::start_contained(&launch, &BTreeMap::new(), false, Some(&readonly)).is_err());
    assert!(!directory.path().join("started").exists());

    let writable = std::fs::OpenOptions::new()
        .write(true)
        .open(&placement)
        .unwrap();
    let bridge =
        Bridge::start_contained(&launch, &BTreeMap::new(), false, Some(&writable)).unwrap();
    tokio::time::timeout(Duration::from_secs(2), bridge.ended())
        .await
        .unwrap();
    assert!(directory.path().join("started").exists());
}

#[tokio::test]
async fn detached_output_is_replayed() {
    let bridge = Bridge::start(&launch(), &BTreeMap::new()).unwrap();
    assert!(bridge.send(b"held".to_vec()).await);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let backlog = bridge.backlog().await;
        if !backlog.is_empty() {
            assert_eq!(backlog, vec![Outbound::Frame(b"held".to_vec())]);
            break;
        }
        assert!(tokio::time::Instant::now() < deadline);
        tokio::task::yield_now().await;
    }
    bridge.terminate().await.unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn primary_exit_remains_observable_without_active_subscribers() {
    let mut launch = launch();
    launch.args = vec!["-c".into(), "exit 0".into()];
    let bridge = Bridge::start(&launch, &BTreeMap::new()).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !bridge.is_ended() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("exit state remains observable without a waiting subscriber");
    tokio::time::timeout(Duration::from_millis(100), bridge.ended())
        .await
        .expect("late subscribers observe the retained exit state");
}

#[cfg(unix)]
#[tokio::test]
async fn close_terminates_descendants_after_the_primary_has_exited() {
    let mut launch = launch();
    launch.args = vec!["-c".into(), "sleep 30 & printf '%s\\n' $!".into()];
    let bridge = Bridge::start(&launch, &BTreeMap::new()).unwrap();
    let mut output = bridge.subscribe();
    let descendant = match tokio::time::timeout(Duration::from_secs(2), output.recv())
        .await
        .unwrap()
        .unwrap()
    {
        Outbound::Frame(bytes) => String::from_utf8(bytes).unwrap().parse::<i32>().unwrap(),
        other => panic!("expected descendant PID, got {other:?}"),
    };
    tokio::time::timeout(Duration::from_secs(2), bridge.ended())
        .await
        .expect("bridge primary exited");
    // On Linux the slot custodian closes the tree when the program exits, and
    // the bridge ends only after that.
    #[cfg(target_os = "linux")]
    assert_ne!(unsafe { libc::kill(descendant, 0) }, 0);
    #[cfg(not(target_os = "linux"))]
    {
        assert_eq!(unsafe { libc::kill(descendant, 0) }, 0);
        bridge.terminate().await.unwrap();
        assert_ne!(unsafe { libc::kill(descendant, 0) }, 0);
    }
}

#[tokio::test]
async fn native_stdout_keeps_foreign_and_malformed_session_frames_on_the_bound_stream() {
    let frames = [
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"child"}}"#,
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"earlier"}}"#,
        r#"{"jsonrpc":"2.0","id":"approval","method":"session/request_permission","params":{"sessionId":"fork"}}"#,
        r#"{"jsonrpc":"2.0","method":"session/update","params":{}}"#,
        r#"{"jsonrpc":"2.0","id":"approval","method":"session/request_permission","params":{"sessionId":42}}"#,
        r#"{"jsonrpc":"2.0","id":"load","error":{"code":-32602,"message":"synthetic failure"}}"#,
    ];
    let bridge = Bridge::start(&launch(), &BTreeMap::new()).unwrap();
    bridge
        .retained_output
        .bind_conversation(ConversationId::new("recorded"));
    assert_eq!(bridge.select_output_acknowledgement(true), Ok(true));
    let mut changed = bridge.retained_output.subscribe();

    for frame in frames {
        assert!(bridge.send(frame.as_bytes().to_vec()).await);
    }
    let initial = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let snapshot = bridge.retained_output.snapshot(0).await.unwrap();
            if snapshot.frames.len() == frames.len() {
                break snapshot.frames;
            }
            changed.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    for (index, (frame, expected)) in initial.iter().zip(frames).enumerate() {
        assert_eq!(frame.cursor, index as u64 + 1);
        assert_eq!(frame.bytes.as_ref(), expected.as_bytes());
    }
    assert_eq!(
        bridge.retained_output.snapshot(0).await.unwrap().frames,
        initial
    );
    finish_shell_fixture(&bridge).await;
}

#[tokio::test]
async fn native_stdout_replay_over_both_windows_preserves_every_original_frame() {
    let mut launch = launch();
    let payload = "x".repeat(1024);
    let count = 16_421_u64;
    launch.args = vec!["-c".into(), format!("i=1; while [ \"$i\" -le {count} ]; do printf '%s:%s\\n' \"$i\" '{payload}'; i=$((i+1)); done")];
    let bridge = Bridge::start(&launch, &BTreeMap::new()).unwrap();
    assert_eq!(bridge.select_output_acknowledgement(true), Ok(true));
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut changed = bridge.retained_output.subscribe();
    let mut cursor = 0;
    let mut bytes = 0;
    tokio::time::timeout(Duration::from_secs(20), async {
        while cursor < count {
            let snapshot = bridge.retained_output.snapshot(cursor).await.unwrap();
            if snapshot.frames.is_empty() {
                changed.changed().await.unwrap();
                continue;
            }
            for frame in snapshot.frames {
                cursor += 1;
                assert_eq!(frame.cursor, cursor);
                assert_eq!(
                    frame.bytes.as_ref(),
                    format!("{cursor}:{payload}").as_bytes()
                );
                bytes += frame.bytes.len();
                assert!(
                    bridge
                        .retained_output
                        .acknowledge(bridge.retained_output.stream_id(), cursor)
                        .await
                );
            }
        }
        bridge.ended().await;
    })
    .await
    .expect("native stdout must drain without retention loss");
    assert!(bytes > BUFFER_BYTES);
    bridge.terminate().await.unwrap();
}

#[tokio::test]
async fn retiring_a_detached_bridge_cancels_a_backpressured_stdout_reader() {
    let mut launch = launch();
    launch.args = vec![
        "-c".into(),
        format!("while :; do printf '%s\\n' '{}'; done", "x".repeat(1024)),
    ];
    let bridge = Bridge::start(&launch, &BTreeMap::new()).unwrap();
    assert_eq!(bridge.select_output_acknowledgement(true), Ok(true));
    tokio::time::sleep(Duration::from_millis(100)).await;
    tokio::time::timeout(Duration::from_secs(5), bridge.terminate())
        .await
        .unwrap()
        .unwrap();
    let reader = bridge.reader.clone();
    drop(bridge);
    tokio::time::timeout(Duration::from_secs(1), async {
        while !reader.is_finished() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("retired detached bridge must not leave a capacity waiter behind");
}

#[tokio::test]
async fn recovery_lease_is_single_use_and_binds_the_writer_fence() {
    let bridge = Bridge::start_with_recovery(&launch(), &BTreeMap::new(), true).unwrap();
    let request = recovery_request("a".repeat(32).as_str(), 7);
    assert!(bridge
        .reserve_capacity_recovery(&request.challenge, request.writer_fence)
        .await
        .is_ok());
    assert!(matches!(
        bridge
            .reserve_capacity_recovery(&request.challenge, request.writer_fence + 1)
            .await,
        Err(cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryError::IdentityConflict)
    ));
    assert!(!bridge.consume_capacity_recovery(&request.challenge).await);
    observe_input(&bridge, serde_json::json!({"id":"load", "method":"session/load", "params":{"sessionId":"conversation"}})).await;
    observe_output(&bridge, serde_json::json!({"id":"load", "result":{}})).await;
    bridge
        .capacity_recovery_proof(&request, "/tmp".into())
        .await
        .unwrap();
    assert!(bridge.consume_capacity_recovery(&request.challenge).await);
    assert!(!bridge.consume_capacity_recovery(&request.challenge).await);
    bridge.terminate().await.unwrap();
}

#[tokio::test]
async fn recovery_proof_requires_the_reserved_lease_and_preserves_no_input_path() {
    let bridge = Bridge::start_with_recovery(&launch(), &BTreeMap::new(), true).unwrap();
    let request = recovery_request("c".repeat(32).as_str(), 9);
    assert!(matches!(
        bridge
            .capacity_recovery_proof(&request, "/tmp".into())
            .await,
        Err(cma_runtime_wire::agent_capacity_recovery::CapacityRecoveryError::IdentityConflict)
    ));
    bridge
        .reserve_capacity_recovery(&request.challenge, request.writer_fence)
        .await
        .unwrap();
    observe_input(&bridge, serde_json::json!({"id":"load", "method":"session/load", "params":{"sessionId":"conversation"}})).await;
    observe_output(&bridge, serde_json::json!({"id":"load", "result":{}})).await;
    bridge.retained_output.retain(b"retained").await;
    assert_eq!(bridge.select_output_acknowledgement(true), Ok(true));
    let proof = bridge
        .capacity_recovery_proof(&request, "/tmp".into())
        .await
        .unwrap();
    assert_eq!(proof.confirmation.request, request);
    assert_eq!(proof.confirmation.output.acknowledged_through, 0);
    assert_eq!(proof.confirmation.output.first_retained, 1);
    assert_eq!(proof.confirmation.output.observed_through, 1);
    bridge.terminate().await.unwrap();
}

async fn observe_input(bridge: &Bridge, frame: serde_json::Value) {
    bridge
        .observation
        .as_ref()
        .unwrap()
        .lock()
        .await
        .input(&serde_json::to_vec(&frame).unwrap());
}

async fn observe_output(bridge: &Bridge, frame: serde_json::Value) {
    bridge
        .observation
        .as_ref()
        .unwrap()
        .lock()
        .await
        .output(&serde_json::to_vec(&frame).unwrap());
}

#[tokio::test]
async fn recovery_failed_load_cannot_authorize_a_proof() {
    let bridge = Bridge::start_with_recovery(&launch(), &BTreeMap::new(), true).unwrap();
    let request = recovery_request(&"d".repeat(32), 10);
    observe_input(&bridge, serde_json::json!({"id":"load", "method":"session/load", "params":{"sessionId":"conversation"}})).await;
    observe_output(
        &bridge,
        serde_json::json!({"id":"load", "error":{"code":-32603, "message":"load failed"}}),
    )
    .await;
    bridge
        .reserve_capacity_recovery(&request.challenge, request.writer_fence)
        .await
        .unwrap();
    let proof = bridge
        .capacity_recovery_proof(&request, "/tmp".into())
        .await;
    bridge.terminate().await.unwrap();
    assert!(proof.is_err(), "failed load authorized proof: {proof:?}");
}

#[tokio::test]
async fn recovery_unrelated_response_preserves_a_working_prompt() {
    let bridge = Bridge::start_with_recovery(&launch(), &BTreeMap::new(), true).unwrap();
    observe_input(&bridge, serde_json::json!({"id":"load", "method":"session/load", "params":{"sessionId":"conversation"}})).await;
    observe_output(&bridge, serde_json::json!({"id":"load", "result":{}})).await;
    let prompt = cma_runtime_wire::prompt_identity::PromptIdentity::new("conversation", 1, 1);
    observe_input(&bridge, serde_json::json!({"id":prompt.as_str(), "method":"session/prompt", "params":{"sessionId":"conversation"}})).await;
    observe_output(&bridge, serde_json::json!({"id":"initialize", "error":{"code":-32603, "message":"Already initialized"}})).await;
    let state = bridge
        .observation
        .as_ref()
        .unwrap()
        .lock()
        .await
        .native_state
        .clone();
    bridge.terminate().await.unwrap();
    assert_eq!(
        state,
        Some(ConfirmedAgentState::Working {
            prompt_id: prompt.as_str().into()
        })
    );
}

#[tokio::test]
async fn recovery_default_off_bypasses_native_observation() {
    let bridge = Bridge::start(&launch(), &BTreeMap::new()).unwrap();
    let mut output = bridge.subscribe();
    for frame in [
        serde_json::json!({"id":"load","method":"session/load","params":{"sessionId":"conversation"}}),
        serde_json::json!({"id":"load","result":{}}),
    ] {
        let bytes = serde_json::to_vec(&frame).unwrap();
        assert!(bridge.send(bytes.clone()).await);
        assert_eq!(output.recv().await.unwrap(), Outbound::Frame(bytes));
    }
    let bypassed = bridge.observation.is_none();
    assert_eq!(
        bridge.reserve_capacity_recovery(&"a".repeat(32), 1).await,
        Err(CapacityRecoveryError::Unsupported)
    );
    bridge.terminate().await.unwrap();
    assert!(
        bypassed,
        "default-off runtime performed native state tracking"
    );
}

#[path = "bridge_recovery_tests.rs"]
mod recovery_tests;
