use super::*;
use crate::hosted::live::permission_state::MAX_OPTION_BYTES;
use crate::hosted::live::process_ingress_test_support::{process_budget_lock, wait_for_process_budget};
use crate::hosted::live::update_relay::UpdateRelay;
use crate::ingress_budget::IngressBudget;

fn stream() -> uuid::Uuid {
    uuid::Uuid::from_u128(1702)
}

fn retained_payload(cursor: u64, value: &serde_json::Value) -> Vec<u8> {
    let mut bytes = stream().as_bytes().to_vec();
    bytes.extend_from_slice(&cursor.to_be_bytes());
    bytes.extend(serde_json::to_vec(value).unwrap());
    bytes
}

async fn send_retained(server: &mut ServerSocket, cursor: u64, value: serde_json::Value) {
    let mut frame = vec![LANE_RETAINED_OUTPUT];
    frame.extend(retained_payload(cursor, &value));
    server.send(Message::Binary(frame)).await.unwrap();
}

async fn open_bounded(
    mut configured: HostedAgentOpenSettings,
    bounded_relay: bool,
) -> (
    OpenedBridge,
    ServerSocket,
    mpsc::Receiver<ConversationUpdate>,
) {
    let (client, mut server) = socket_pair().await;
    server
        .send(Message::Text(
            serde_json::json!({
                "t": "ready",
                "wireVersion": 1,
                "lanes": ["ctl", "conv"],
                "agentId": "agent-1",
                "outputAcknowledgement": { "version": 1, "streamId": stream() },
            })
            .to_string(),
        ))
        .await
        .unwrap();
    configured.output_json_budget |= configured.coordinated_ingress;
    configured.shared_runtime_output |= configured.coordinated_ingress;
    let (updates, mut received) = mpsc::channel(8);
    let opening = tokio::spawn(Bridge::open_with_relay_policy(
        client,
        "agent-1",
        "/workspace".into(),
        (configured, None, (bounded_relay, None)),
        None,
        None,
        updates,
    ));
    let initialize = receive_json(&mut server).await;
    send_retained(
        &mut server,
        1,
        serde_json::json!({ "jsonrpc": "2.0", "id": initialize["id"], "result": {} }),
    )
    .await;
    let session = receive_json(&mut server).await;
    send_retained(
        &mut server,
        2,
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": session["id"],
            "result": { "sessionId": "conversation-1" },
        }),
    )
    .await;
    let opened = opening.await.unwrap().unwrap();
    for cursor in 1..=2 {
        let update = tokio::time::timeout(Duration::from_secs(2), received.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(update.delivery_receipt().unwrap().source.cursor, cursor);
    }
    (opened, server, received)
}

#[derive(Clone, Copy)]
struct DispatchPolicyCase {
    name: &'static str,
    coordinated_ingress: bool,
    retained_json: bool,
    bounded_raw_output: bool,
    bounded_permission_state: bool,
    bounded_relay: bool,
}

#[tokio::test]
async fn prompt_dispatch_failure_under_bounded_ingress_never_fabricates_a_terminal() {
    let _process_budget = process_budget_lock().await;
    let before = IngressBudget::process().available_bytes();
    let cases = [
        DispatchPolicyCase {
            name: "coordinated_ingress_and_bounded_relay",
            coordinated_ingress: true,
            retained_json: true,
            bounded_raw_output: true,
            bounded_permission_state: true,
            bounded_relay: true,
        },
        DispatchPolicyCase {
            name: "coordinated_ingress_only",
            coordinated_ingress: true,
            retained_json: true,
            bounded_raw_output: true,
            bounded_permission_state: true,
            bounded_relay: false,
        },
        DispatchPolicyCase {
            name: "bounded_relay_only",
            coordinated_ingress: false,
            retained_json: false,
            bounded_raw_output: false,
            bounded_permission_state: false,
            bounded_relay: true,
        },
        DispatchPolicyCase {
            name: "bounded_permission_state_only",
            coordinated_ingress: false,
            retained_json: false,
            bounded_raw_output: false,
            bounded_permission_state: true,
            bounded_relay: false,
        },
        DispatchPolicyCase {
            name: "bounded_raw_output_only",
            coordinated_ingress: false,
            retained_json: false,
            bounded_raw_output: true,
            bounded_permission_state: false,
            bounded_relay: false,
        },
        DispatchPolicyCase {
            name: "retained_json_only",
            coordinated_ingress: false,
            retained_json: true,
            bounded_raw_output: false,
            bounded_permission_state: false,
            bounded_relay: false,
        },
    ];

    for case in cases {
        for recoverable_input in [true, false] {
            let mut configured = settings(None, false);
            configured.coordinated_ingress = case.coordinated_ingress;
            configured.retained_json = case.retained_json;
            configured.bounded_raw_output = case.bounded_raw_output;
            configured.bounded_permission_state = case.bounded_permission_state;
            let (opened, _server, mut received) =
                open_bounded(configured, case.bounded_relay).await;
            opened.bridge.retired.store(true, Ordering::SeqCst);
            let input = if recoverable_input {
                ConversationInput::RecoverablePrompt {
                    content: vec![ContentBlock::from("preserve active turn")],
                    prompt_id: crate::PromptIdentity::new("conversation-1", 1, 2),
                }
            } else {
                ConversationInput::Prompt(vec![ContentBlock::from("preserve active turn")])
            };
            let sent = opened.channel.input.send_classified(input).await;
            assert!(
                matches!(
                    sent,
                    crate::ConversationSendOutcome::PreWriteFailure(
                        crate::AdapterError::PromptNotWritten(_)
                    )
                ),
                "case={} recoverable_input={recoverable_input} sent={sent:?}",
                case.name
            );
            assert!(
                tokio::time::timeout(Duration::from_millis(60), received.recv())
                    .await
                    .is_err(),
                "case={} recoverable_input={recoverable_input} fabricated a terminal on dispatch error",
                case.name
            );
            assert_eq!(opened.bridge.owned_prompt_waiters.load(Ordering::SeqCst), 0);
            assert!(opened.bridge.pending.lock().await.is_empty());
            stop(opened).await;
        }
    }
    wait_for_process_budget(before).await;
}

#[tokio::test]
async fn prompt_write_uncertainty_under_coordinated_ingress_and_bounded_relay_preserves_turn() {
    let _process_budget = process_budget_lock().await;
    let before = IngressBudget::process().available_bytes();
    let mut configured = settings(None, false);
    configured.coordinated_ingress = true;
    configured.retained_json = true;
    configured.bounded_raw_output = true;
    configured.bounded_permission_state = true;
    let (opened, mut server, mut received) = open_bounded(configured, true).await;
    // Close the peer socket so session/prompt fails inside send_frame (ambiguous write).
    let _ = server.close(None).await;
    drop(server);
    tokio::time::sleep(Duration::from_millis(20)).await;
    let sent = opened
        .channel
        .input
        .send_classified(ConversationInput::RecoverablePrompt {
            content: vec![ContentBlock::from("uncertain dispatch")],
            prompt_id: crate::PromptIdentity::new("conversation-1", 1, 3),
        })
        .await;
    assert!(
        !matches!(sent, crate::ConversationSendOutcome::WriteConfirmed),
        "closed peer must not confirm prompt write: {sent:?}"
    );
    let fabricated = tokio::time::timeout(Duration::from_millis(80), received.recv()).await;
    assert!(
        matches!(fabricated, Err(_) | Ok(None)),
        "dispatch uncertainty under coordinated ingress + bounded relay fabricated {fabricated:?}"
    );
    assert_eq!(opened.bridge.owned_prompt_waiters.load(Ordering::SeqCst), 0);
    assert!(opened.bridge.pending.lock().await.is_empty());
    stop(opened).await;
    wait_for_process_budget(before).await;
}

#[tokio::test]
async fn bounded_output_refusal_in_capture_or_delivery_does_not_advance_last_received() {
    let _process_budget = process_budget_lock().await;
    let before = IngressBudget::process().available_bytes();
    let cases = [
        ("bounded_raw_output", false, true, false, false, false),
        ("retained_json", true, false, false, false, false),
        ("bounded_permission_state", false, false, true, false, false),
        ("coordinated_and_relay", true, true, true, true, true),
    ];
    for (name, retained_json, bounded_raw, bounded_perm, coordinated, bounded_relay) in cases {
        let mut configured = settings(None, false);
        configured.retained_json = retained_json;
        configured.bounded_raw_output = bounded_raw;
        configured.bounded_permission_state = bounded_perm;
        configured.coordinated_ingress = coordinated;
        let (opened, mut server, _received) = open_bounded(configured, bounded_relay).await;
        let (capture, mut effects) = UpdateRelay::capture();
        let refused_frame = if bounded_perm {
            // Fails inside capture_output after HeldOutput construction.
            retained_payload(
                3,
                &serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 9,
                    "method": "session/request_permission",
                    "params": {
                        "sessionId": "conversation-1",
                        "toolCall": { "toolCallId": "tool", "title": "Permission" },
                        "options": [{
                            "optionId": "x".repeat(MAX_OPTION_BYTES + 1),
                            "name": "Allow",
                            "kind": "allow_once",
                        }],
                    }
                }),
            )
        } else {
            // Fails inside deliver_output after HeldOutput construction.
            retained_payload(
                3,
                &serde_json::json!({
                    "jsonrpc": "2.0",
                    "method": "session/update",
                    "params": {
                        "sessionId": "wrong-conversation",
                        "update": {
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "refused" },
                        },
                    }
                }),
            )
        };
        let err = opened
            .bridge
            .receive_output(&refused_frame, &capture)
            .await
            .unwrap_err();
        assert!(
            matches!(err, AdapterError::Rejected(_)),
            "case={name} err={err:?}"
        );
        if bounded_perm {
            assert_eq!(receive_json(&mut server).await["error"]["code"], -32002);
        }
        assert!(effects.try_recv().is_err(), "case={name}");
        // Same cursor 3 must still be accepted after refusal (proving last_received stayed at 2).
        let valid_frame = retained_payload(
            3,
            &serde_json::json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": "conversation-1",
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "accepted" },
                    },
                }
            }),
        );
        opened
            .bridge
            .receive_output(&valid_frame, &capture)
            .await
            .unwrap_or_else(|error| {
                panic!("case={name} cursor 3 was rejected after refusal: {error:?}")
            });
        let accepted = effects.try_recv().unwrap();
        assert_eq!(accepted.delivery_receipt().unwrap().source.cursor, 3);
        stop(opened).await;
    }
    wait_for_process_budget(before).await;
}
