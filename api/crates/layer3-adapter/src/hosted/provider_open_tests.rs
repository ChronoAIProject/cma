use super::*;
use crate::owner_protocol::{scope, test_support::TestAuthority, TransportAuthority};

#[tokio::test]
async fn open_pins_one_endpoint_and_retires_the_authenticated_link() {
    open_with_output_policy(false, false, false, false).await;
}

#[tokio::test]
async fn transport_overrides_renderer_shared_policy_in_both_directions() {
    for shared in [false, true] {
        open_with_output_policy(shared, true, false, false).await;
    }
}

#[tokio::test]
async fn owned_open_and_attachment_each_negotiate_and_keep_a_lease_on_link() {
    open_with_output_policy(false, false, true, false).await;
}

#[tokio::test]
async fn owned_reconnect_negotiates_once_and_loads_the_retained_conversation() {
    open_with_output_policy(false, false, true, true).await;
}

async fn open_with_output_policy(shared: bool, retained: bool, owned: bool, resume: bool) {
    let (_, negotiations) = measure_open(shared, retained, owned, resume, Duration::ZERO).await;
    assert_eq!(
        negotiations,
        usize::from(owned) * if resume { 1 } else { 2 },
        "the runtime confirms attachment custody"
    );
}

#[tokio::test]
#[ignore = "local delayed-boundary measurement; run explicitly on bound RED and GREEN sources"]
async fn receiver_open_delayed_boundary_measurement() {
    for resume in [false, true] {
        let mut milliseconds = Vec::new();
        let mut negotiations = Vec::new();
        for _ in 0..20 {
            let (elapsed, count) =
                measure_open(false, false, true, resume, Duration::from_millis(20)).await;
            milliseconds.push(elapsed.as_secs_f64() * 1000.0);
            negotiations.push(count);
        }
        let mut sorted = milliseconds.clone();
        sorted.sort_by(f64::total_cmp);
        println!(
            "{}",
            serde_json::json!({
                "fixture": "actual_provider_open_delayed_receiver",
                "resume": resume, "n": milliseconds.len(), "each_receiver_response_delay_ms": 20,
                "p50_ms": sorted[9], "p95_ms": sorted[18], "max_ms": sorted[19],
                "samples_ms": milliseconds, "negotiations": negotiations,
                "production_or_full_create_measurement": false,
            })
        );
    }
}

#[allow(clippy::result_large_err)]
async fn measure_open(
    shared: bool,
    retained: bool,
    owned: bool,
    resume: bool,
    receiver_delay: Duration,
) -> (Duration, usize) {
    let authority = TestAuthority::new(7);
    let expected_owner = authority.owner();
    let handle = RuntimeHandle::new("runtime-1");
    let (request, control_response) = super::super::open::open_fixture();
    let expected_request = request.clone();
    let expected = control_response.clone();
    let runtime = listener().await;
    let runtime_address = runtime.local_addr().expect("runtime address");
    let websocket_request = Arc::new(StdMutex::new(None));
    let observed_websocket = Arc::clone(&websocket_request);
    let runtime_task = tokio::spawn(async move {
        let mut control_request = None;
        let mut confirmations = 0;
        let websocket = loop {
            let (mut stream, _) = runtime.accept().await.unwrap();
            let mut method = [0; 4];
            assert_eq!(stream.peek(&mut method).await.unwrap(), 4);
            if &method == b"GET " {
                break stream;
            }
            let request = request_text(read_request(&mut stream).await);
            let (headers, body) = request.split_once("\r\n\r\n").unwrap();
            if headers.starts_with("POST /proxy/3001/runtime/agents/open-complete ") {
                assert_eq!(headers.contains(&expected_owner.header().unwrap()), owned);
                assert_eq!(
                    serde_json::from_str::<crate::wire::v4::OpenAgentCompleteRequest>(body)
                        .unwrap(),
                    expected_request
                );
                assert!(control_request.replace(request).is_none());
                stream
                    .write_all(&json_response(&control_response))
                    .await
                    .unwrap();
            } else {
                assert!(owned);
                let response = if headers.lines().next().unwrap().contains("/challenge ") {
                    serde_json::json!({
                        "protocol": 1, "nonce": uuid::Uuid::new_v4(),
                        "valid_for_ms": crate::owner_protocol::RECEIVER_LEASE_MS,
                    })
                } else {
                    assert!(headers.lines().next().unwrap().contains("/confirm "));
                    confirmations += 1;
                    serde_json::json!({"protocol": 1, "owner": expected_owner})
                };
                tokio::time::sleep(receiver_delay).await;
                stream.write_all(&json_response(&response)).await.unwrap();
            }
            stream.shutdown().await.unwrap();
        };
        let mut websocket = tokio_tungstenite::accept_hdr_async(
            websocket,
            move |request: &Request, response: Response| {
                let auth = request
                    .headers()
                    .get("OPEN-SANDBOX-API-KEY")
                    .and_then(|value| value.to_str().ok())
                    .map(str::to_string);
                *observed_websocket
                    .lock()
                    .expect("WebSocket request record lock") =
                    Some((request.uri().to_string(), auth));
                Ok(response)
            },
        )
        .await
        .expect("WebSocket handshake succeeds");
        let mut ready = serde_json::json!({
            "t": "ready", "wireVersion": 1,
            "lanes": ["ctl", "conv"], "agentId": "agent-1",
        });
        let retained_wire = retained || owned || !resume;
        if retained_wire {
            ready["outputAcknowledgement"] = serde_json::json!({
                "version": 1, "streamId": uuid::Uuid::from_u128(1),
            });
        }
        if !resume {
            ready["reattachedOutput"] =
                super::super::open::fixture_ready_boundary(uuid::Uuid::from_u128(1));
        }
        if owned {
            ready["managerOwnership"] = serde_json::json!({
                "protocol": crate::owner_protocol::OWNER_PROTOCOL_VERSION,
                "owner": expected_owner,
            });
        }
        websocket
            .send(Message::Text(ready.to_string()))
            .await
            .expect("Ready sends");
        let initialize = receive_websocket_json(&mut websocket).await;
        assert_eq!(initialize["method"], "initialize");
        answer_policy(
            &mut websocket,
            &initialize,
            serde_json::json!({}),
            retained_wire,
            1,
        )
        .await;
        let session = receive_websocket_json(&mut websocket).await;
        assert_eq!(session["method"], "session/load");
        assert_eq!(session["params"]["sessionId"], "conversation-1");
        assert_eq!(
            session["params"]["cwd"],
            control_response.receipt.resources.worktree_path
        );
        answer_policy(
            &mut websocket,
            &session,
            serde_json::json!({ "sessionId": "conversation-1" }),
            retained_wire,
            2,
        )
        .await;
        if retained {
            retained_frame(&mut websocket, 3, serde_json::json!({
                "jsonrpc": "2.0", "method": "session/update", "params": {
                    "sessionId": "conversation-1", "update": {
                        "sessionUpdate": "agent_message_chunk", "content": {"type":"text", "text":"shared payload"},
                    },
                },
            })).await;
        }
        while let Some(frame) = websocket.next().await {
            match frame {
                Ok(Message::Close(_)) | Err(_) => break,
                _ => {}
            }
        }
        (control_request, confirmations)
    });

    let provider = listener().await;
    let provider_address = provider.local_addr().expect("provider address");
    let endpoint = serde_json::json!({
        "endpoint": format!("{runtime_address}/proxy/3001"),
    });
    let provider_task = serve_endpoint(provider, endpoint, if resume { 1 } else { 2 });
    let factory: Arc<dyn CheckpointArchiveStoreFactory> = Arc::new(RecordingFactory::default());
    let transport = ProviderHostedControlTransport::new(
        SandboxClient::new(format!("http://{provider_address}"), "provider-secret"),
        factory,
    )
    .expect("transport builds")
    .with_shared_runtime_output(shared);
    let (updates, mut received) = tokio::sync::mpsc::channel(4);

    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();
    let opening = async {
        let receipt = if resume {
            expected.clone()
        } else {
            let mutation = crate::hosted::HostedMutation::OpenComplete(request);
            match transport.exchange_mutation(&handle, &mutation).await? {
                crate::hosted::HostedMutationReceipt::OpenComplete(receipt) => receipt,
                _ => panic!("expected OpenComplete receipt"),
            }
        };
        assert_eq!(receipt, expected);
        let mut settings = super::super::open::attachment_settings();
        settings.output_json_budget = true;
        settings.shared_runtime_output = !shared;
        transport
            .attach_agent(
                &handle,
                &receipt.receipt.resources.agent_id,
                receipt.authority_fence,
                receipt.receipt.conversation_id.0.as_ref(),
                &receipt.receipt.resources.worktree_path,
                settings,
                updates,
            )
            .await
    };
    let started = std::time::Instant::now();
    let result = if owned {
        scope(authority.clone(), opening).await
    } else {
        opening.await
    };
    let channel = result.expect("agent attaches through concrete transport");
    let elapsed = started.elapsed();
    assert_eq!(channel.conversation_id.as_deref(), Some("conversation-1"));
    assert_eq!(transport.state.lock().await.links.len(), 1);
    assert_eq!(
        transport
            .state
            .lock()
            .await
            .links
            .values()
            .next()
            .unwrap()
            ._ownership
            .is_some(),
        owned,
    );
    if retained {
        for cursor in 1..=3 {
            let update = tokio::time::timeout(Duration::from_secs(2), received.recv())
                .await
                .unwrap()
                .unwrap();
            let ConversationUpdate::RuntimeOutput { receipt, update } = update else {
                panic!("retained receipt required")
            };
            assert_eq!(receipt.source.cursor, cursor);
            if cursor == 3 {
                let effect = update.expect("domain effect required");
                assert_eq!(effect.is_shared(), shared);
                assert_eq!(std::ptr::eq(&*effect, &*effect.clone()), shared);
            }
        }
    }

    provider_task.await.expect("provider fixture completes");
    transport
        .retire(&handle)
        .await
        .expect("runtime links retire");
    assert!(transport.state.lock().await.links.is_empty());
    let (control_request, confirmations) = runtime_task.await.expect("runtime fixture completes");
    if let Some(request) = control_request {
        assert!(!resume);
        assert!(request
            .to_ascii_lowercase()
            .contains("open-sandbox-api-key: provider-secret"));
    } else {
        assert!(resume);
    }
    assert_eq!(
        confirmations,
        if owned {
            if resume {
                1
            } else {
                2
            }
        } else {
            0
        }
    );
    assert_eq!(
        websocket_request
            .lock()
            .expect("WebSocket request record lock")
            .as_ref(),
        Some(&(
            format!(
                "/proxy/3001/runtime/agents/agent-1/conversation?{}",
                if resume {
                    "outputAck=1".into()
                } else {
                    super::super::open::fixture_attachment_query(&"a".repeat(64))
                },
            ),
            Some("provider-secret".into()),
        ))
    );
    (elapsed, confirmations)
}

async fn retained_frame(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    cursor: u64,
    value: serde_json::Value,
) {
    let mut frame = vec![0x04];
    frame.extend_from_slice(uuid::Uuid::from_u128(1).as_bytes());
    frame.extend_from_slice(&cursor.to_be_bytes());
    frame.extend(serde_json::to_vec(&value).unwrap());
    socket.send(Message::Binary(frame)).await.unwrap();
}

async fn answer_policy(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    request: &serde_json::Value,
    result: serde_json::Value,
    retained: bool,
    cursor: u64,
) {
    if retained {
        retained_frame(
            socket,
            cursor,
            serde_json::json!({"jsonrpc":"2.0", "id":request["id"], "result":result}),
        )
        .await;
    } else {
        answer_websocket(socket, request, result).await;
    }
}

async fn answer_websocket(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    request: &serde_json::Value,
    result: serde_json::Value,
) {
    let mut frame = vec![crate::hosted::acp::LANE_CONVERSATION];
    frame.extend(
        serde_json::to_vec(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": request["id"].clone(),
            "result": result,
        }))
        .expect("ACP response serializes"),
    );
    socket
        .send(Message::Binary(frame))
        .await
        .expect("ACP response sends");
}

pub(super) fn serve_endpoint_twice(
    listener: tokio::net::TcpListener,
    endpoint: serde_json::Value,
) -> tokio::task::JoinHandle<()> {
    serve_endpoint(listener, endpoint, 2)
}

fn serve_endpoint(
    listener: tokio::net::TcpListener,
    endpoint: serde_json::Value,
    requests: usize,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        for _ in 0..requests {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = request_text(read_request(&mut stream).await);
            assert!(request.starts_with(
                "GET /v1/sandboxes/runtime-1/endpoints/9090?use_server_proxy=true HTTP/1.1"
            ));
            stream.write_all(&json_response(&endpoint)).await.unwrap();
            stream.shutdown().await.unwrap();
        }
    })
}
