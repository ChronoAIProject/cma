use super::*;
use serde_json::json;
#[cfg(unix)]
use sha2::{Digest, Sha256};

#[cfg(target_os = "linux")]
#[tokio::test]
async fn bridge_retains_the_spawn_time_session_identity_after_reaping() {
    use crate::writer_process::slot_process_group::capture_slot_leader;

    let bridge = Bridge::start(&launch(), &BTreeMap::new()).unwrap();
    let identity = bridge.writer_session_identity().unwrap();
    assert_eq!(bridge.writer_session_root(), Some(identity.0));
    assert_eq!(capture_slot_leader(identity.0), Some(identity));
    finish_shell_fixture(&bridge).await;
    assert_eq!(bridge.writer_session_identity(), Some(identity));
}

#[cfg(unix)]
#[tokio::test]
async fn v4_reattachment_keeps_stream_cursor_and_acknowledged_digest() {
    use crate::manager_ownership::ManagerOwnership;
    use cma_runtime_wire::owner_protocol::{
        OwnerConfirmation, TransportOwner, OWNER_PROTOCOL_VERSION,
    };
    use cma_runtime_wire::wire::v4::{OpenAgentCompleteReceipt, PreparedAgentResources};

    let mut launch = launch();
    launch.operation_id = "1".repeat(64);
    launch.args[1] = r#"
while IFS= read -r line; do
    case "$line" in
        *'"method":"initialize"'*)
            printf '%s\n' '{"jsonrpc":"2.0","id":"cma-runtime-initialize","result":{"protocolVersion":1}}'
            ;;
        *'"method":"session/new"'*)
            printf '%s\n' '{"jsonrpc":"2.0","id":"cma-runtime-session","result":{"sessionId":"conversation"}}'
            ;;
        *'"method":"session/prompt"'*)
            printf '%s\n' "$PREFIX" "$TERMINAL"
            ;;
        *) exit 1 ;;
    esac
done
"#
    .into();
    let conversation = ConversationId::new("conversation");
    let prompt = cma_runtime_wire::prompt_identity::PromptIdentity::new("conversation", 3, 7);
    let prefix =
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"conversation"}}"#;
    let terminal = json!({
        "jsonrpc":"2.0", "id":prompt.as_str(), "result":{"stopReason":"end_turn"}
    })
    .to_string();
    let environment = BTreeMap::from([
        ("PREFIX".into(), prefix.into()),
        ("TERMINAL".into(), terminal.clone()),
    ]);
    let bridge = Bridge::start_contained(&launch, &environment, true, None).unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    assert_eq!(
        bridge
            .verify_startup(&launch.cwd, StartupConversation::New, deadline)
            .await
            .unwrap(),
        conversation
    );
    let receipt = OpenAgentCompleteReceipt {
        rt_op_id: launch.operation_id.clone(),
        resources: PreparedAgentResources {
            agent_id: launch.agent_id.clone(),
            worktree_path: launch.cwd.clone(),
            branch: "fixture".into(),
            base_commit: "a".repeat(40),
            home: launch.home.clone(),
        },
        conversation_id: conversation.clone(),
    };
    let directory = TestDirectory::new();
    let owners = ManagerOwnership::new(directory.path().to_path_buf());
    let attach = |epoch| {
        let owners = &owners;
        let slot = launch.agent_id.clone();
        async move {
            let owner = TransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                agent_id: slot.as_str().into(),
                instance_id: format!("fixture-{epoch}"),
                epoch,
            };
            let challenge = owners.challenge(owner.clone()).await.unwrap();
            owners
                .confirm(OwnerConfirmation {
                    owner: owner.clone(),
                    nonce: challenge.nonce,
                })
                .await
                .unwrap();
            owners.session(slot.as_str(), Some(owner)).await.unwrap()
        }
    };
    let first = attach(1).await;
    let original = bridge
        .reattach_output(
            &receipt.rt_op_id,
            &receipt.resources.agent_id,
            &receipt.conversation_id,
            None,
            &first,
        )
        .await
        .unwrap();
    let pid = bridge.writer_session_root();
    let stream = bridge.retained_output.stream_id();
    assert_eq!(original.boundary.stream_id, stream.to_string());
    let mut changes = bridge.retained_output.subscribe();
    let frame = json!({
        "jsonrpc":"2.0", "id":prompt.as_str(), "method":"session/prompt",
        "params":{"sessionId":"conversation","prompt":[]}
    });
    assert!(
        bridge
            .send_owned(serde_json::to_vec(&frame).unwrap(), first.clone())
            .await
    );
    let original_frames = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let frames = bridge.retained_output.snapshot(0).await.unwrap().frames;
            if frames.len() == 2 {
                break frames;
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .unwrap();
    assert_eq!(original_frames[0].cursor, 1);
    assert_eq!(original_frames[0].bytes.as_ref(), prefix.as_bytes());
    assert_eq!(original_frames[1].cursor, 2);
    assert_eq!(original_frames[1].bytes.as_ref(), terminal.as_bytes());
    assert!(bridge.retained_output.acknowledge(stream, 1).await);

    // Lose the terminal reply after the first owner streamed it, before ACK.
    let successor = attach(2).await;
    for (operation, conversation, expected_stream, owner) in [
        (
            "another operation",
            conversation.clone(),
            stream,
            &successor,
        ),
        (
            launch.operation_id.as_str(),
            ConversationId::new("another conversation"),
            stream,
            &successor,
        ),
        (
            launch.operation_id.as_str(),
            conversation.clone(),
            uuid::Uuid::nil(),
            &successor,
        ),
        (
            launch.operation_id.as_str(),
            conversation.clone(),
            stream,
            &first,
        ),
    ] {
        assert_eq!(
            bridge
                .reattach_output(
                    operation,
                    &launch.agent_id,
                    &conversation,
                    Some(expected_stream),
                    owner
                )
                .await,
            Err(CapacityRecoveryError::IdentityConflict)
        );
    }
    let resumed = bridge
        .reattach_output(
            &receipt.rt_op_id,
            &receipt.resources.agent_id,
            &receipt.conversation_id,
            Some(stream),
            &successor,
        )
        .await
        .unwrap();
    assert_eq!(bridge.writer_session_root(), pid);
    assert_eq!(resumed.boundary.stream_id, original.boundary.stream_id);
    assert_eq!(resumed.boundary.acknowledged_through, 1);
    assert_eq!(resumed.boundary.first_retained, 2);
    assert_eq!(resumed.boundary.observed_through, 2);
    assert_eq!(
        resumed.acknowledged_payload_sha256,
        Some(Sha256::digest(prefix).into())
    );
    assert_eq!(
        bridge
            .retained_output
            .snapshot(resumed.boundary.acknowledged_through)
            .await
            .unwrap()
            .frames,
        &original_frames[1..]
    );
    assert!(bridge.retained_output.acknowledge(stream, 2).await);
    let completed = bridge.retained_output.recovery_evidence().await.unwrap();
    assert_eq!(completed.boundary.acknowledged_through, 2);
    assert_eq!(
        completed.acknowledged_payload_sha256,
        Some(Sha256::digest(terminal).into())
    );
    finish_shell_fixture(&bridge).await;
}

async fn issued() -> (Bridge, CapacityRecoveryRequest) {
    let bridge = Bridge::start_with_recovery(&launch(), &BTreeMap::new(), true).unwrap();
    let request = recovery_request(&"e".repeat(32), 11);
    observe_input(
        &bridge,
        json!({"id":"load","method":"session/load","params":{"sessionId":"conversation"}}),
    )
    .await;
    observe_output(&bridge, json!({"id":"load","result":{}})).await;
    bridge.retained_output.retain(b"retained").await;
    bridge
        .reserve_capacity_recovery(&request.challenge, request.writer_fence)
        .await
        .unwrap();
    let first = bridge
        .capacity_recovery_proof(&request, "/tmp".into())
        .await
        .unwrap();
    assert_eq!(
        bridge
            .capacity_recovery_proof(&request, "/tmp".into())
            .await
            .unwrap(),
        first
    );
    (bridge, request)
}

#[tokio::test]
async fn recovery_snapshot_change_refuses_attachment_and_cannot_reissue_the_challenge() {
    for change in 0..7 {
        let (bridge, request) = issued().await;
        match change {
            0 => {
                let prompt =
                    cma_runtime_wire::prompt_identity::PromptIdentity::new("conversation", 1, 1);
                observe_input(&bridge,json!({"id":prompt.as_str(),"method":"session/prompt","params":{"sessionId":"conversation"}})).await;
            }
            1 => {
                bridge.retained_output.retain(b"new-output").await;
            }
            2 => {
                assert!(
                    bridge
                        .retained_output
                        .acknowledge(bridge.retained_output.stream_id(), 1)
                        .await
                );
            }
            3 => {
                bridge.retained_output.gap().await;
            }
            4 => {
                bridge
                    .observation
                    .as_ref()
                    .unwrap()
                    .lock()
                    .await
                    .pending_output = true;
            }
            5 => {
                bridge.observation.as_ref().unwrap().lock().await.revision = u64::MAX;
            }
            _ => {
                bridge.terminate().await.unwrap();
            }
        }
        assert!(
            !bridge.consume_capacity_recovery(&request.challenge).await,
            "change={change}"
        );
        assert!(
            bridge
                .capacity_recovery_proof(&request, "/tmp".into())
                .await
                .is_err(),
            "change={change}"
        );
        bridge.terminate().await.unwrap();
    }
}

#[tokio::test]
async fn recovery_writer_fences_remain_monotonic_after_consumption_expiry_and_supersession() {
    for disposition in 0..3 {
        let (bridge, request) = issued().await;
        match disposition {
            0 => {
                assert!(bridge.consume_capacity_recovery(&request.challenge).await);
            }
            1 => {
                bridge
                    .capacity_recovery
                    .lock()
                    .await
                    .lease
                    .as_mut()
                    .unwrap()
                    .expires_at = Instant::now();
                assert!(!bridge.consume_capacity_recovery(&request.challenge).await);
            }
            _ => {
                bridge
                    .reserve_capacity_recovery(&"f".repeat(32), request.writer_fence + 1)
                    .await
                    .unwrap();
                assert!(!bridge.consume_capacity_recovery(&request.challenge).await);
            }
        }
        for fence in [0, request.writer_fence - 1, request.writer_fence, u64::MAX] {
            assert!(bridge
                .reserve_capacity_recovery(&"a".repeat(32), fence)
                .await
                .is_err());
        }
        let mut newer = request.clone();
        newer.writer_fence += 2;
        newer.challenge = "b".repeat(32);
        bridge
            .reserve_capacity_recovery(&newer.challenge, newer.writer_fence)
            .await
            .unwrap();
        bridge
            .capacity_recovery_proof(&newer, "/tmp".into())
            .await
            .unwrap();
        assert!(!bridge.consume_capacity_recovery(&request.challenge).await);
        assert!(bridge.consume_capacity_recovery(&newer.challenge).await);
        assert!(!bridge.consume_capacity_recovery(&newer.challenge).await);
        bridge.terminate().await.unwrap();
    }
}

#[tokio::test]
async fn recovery_full_output_window_refuses_promptly_then_rebinds_after_drain() {
    let (bridge, request) = issued().await;
    for _ in 0..2 {
        bridge
            .retained_output
            .retain(&vec![b'x'; MAX_FRAME_BYTES - 128])
            .await;
    }
    let bridge = Arc::new(bridge);
    let publishing = {
        let bridge = bridge.clone();
        tokio::spawn(async move {
            let frame = serde_json::to_vec(&json!({
                "method": "session/update",
                "params": {"sessionId": "conversation", "padding": "x".repeat(4096)}
            }))
            .unwrap();
            publish(
                frame,
                &bridge.output,
                &bridge.pending,
                &bridge.retained_output,
                &bridge.observation,
                None,
            )
            .await;
        })
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if bridge
                .observation
                .as_ref()
                .unwrap()
                .lock()
                .await
                .pending_output
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert!(!tokio::time::timeout(
        Duration::from_secs(1),
        bridge.consume_capacity_recovery(&request.challenge)
    )
    .await
    .unwrap());
    assert!(
        bridge
            .retained_output
            .acknowledge(bridge.retained_output.stream_id(), 3)
            .await
    );
    publishing.await.unwrap();
    let mut newer = request;
    newer.writer_fence += 1;
    newer.challenge = "c".repeat(32);
    bridge
        .reserve_capacity_recovery(&newer.challenge, newer.writer_fence)
        .await
        .unwrap();
    bridge
        .capacity_recovery_proof(&newer, "/tmp".into())
        .await
        .unwrap();
    assert!(bridge.consume_capacity_recovery(&newer.challenge).await);
    bridge.terminate().await.unwrap();
}
