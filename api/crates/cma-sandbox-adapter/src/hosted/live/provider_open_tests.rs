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
async fn owned_open_and_attachment_reuse_one_lease_and_keep_it_on_link() {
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
        usize::from(owned),
        "the runtime confirms attachment custody once and reuses it across open and attach"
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
    let first_cursor = if resume { 3 } else { 1 };
    let stream = uuid::Uuid::from_u128(1);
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
        ready["outputAcknowledgement"] = serde_json::json!({ "version": 1, "streamId": stream });
        let mut boundary = super::super::open::fixture_ready_boundary(stream);
        if resume {
            boundary["boundary"]["acknowledged_through"] = (first_cursor - 1).into();
            boundary["boundary"]["observed_through"] = (first_cursor - 1).into();
            boundary["boundary"]["first_retained"] = first_cursor.into();
            boundary["acknowledgedPayloadSha256"] = "b".repeat(64).into();
        }
        ready["reattachedOutput"] = boundary;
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
        reply_at(
            &mut websocket,
            stream,
            first_cursor,
            &initialize,
            serde_json::json!({}),
        )
        .await;
        let session = receive_websocket_json(&mut websocket).await;
        assert_eq!(session["method"], "session/load");
        assert_eq!(session["params"]["sessionId"], "conversation-1");
        assert_eq!(
            session["params"]["cwd"],
            control_response.receipt.resources.worktree_path
        );
        reply_at(
            &mut websocket,
            stream,
            first_cursor + 1,
            &session,
            serde_json::json!({ "sessionId": "conversation-1" }),
        )
        .await;
        if retained {
            retained_frame(&mut websocket, stream, first_cursor + 2, serde_json::json!({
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
    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{provider_address}"),
        "provider-secret",
    ))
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
            let mutation = crate::hosted::live::HostedMutation::OpenComplete(request.clone());
            match transport.exchange_mutation(&handle, &mutation).await? {
                crate::hosted::live::HostedMutationReceipt::OpenComplete(receipt) => receipt,
                _ => panic!("expected OpenComplete receipt"),
            }
        };
        assert_eq!(receipt, expected);
        let mut settings = super::super::open::attachment_settings();
        settings.output_json_budget = true;
        settings.shared_runtime_output = !shared;
        let attachment = transport.attach_agent(
            &handle,
            &receipt.receipt.resources.agent_id,
            receipt.authority_fence,
            receipt.receipt.conversation_id.0.as_ref(),
            &receipt.receipt.resources.worktree_path,
            settings,
            updates,
        );
        if resume {
            crate::hosted::live::with_hosted_attachment_identity(
                crate::hosted::live::HostedAttachmentIdentity {
                    runtime: handle.clone(),
                    slot: receipt.receipt.resources.agent_id.clone(),
                    authority_fence: receipt.authority_fence,
                    boot_id: request.provenance.as_ref().unwrap().runtime.boot_id.clone(),
                    rt_op_id: receipt.receipt.rt_op_id.clone(),
                    conversation_id: receipt.receipt.conversation_id.clone(),
                    stream_id: Some(stream),
                },
                attachment,
            )
            .await
        } else {
            attachment.await
        }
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
    let (bridge, has_ownership) = {
        let state = transport.state.lock().await;
        assert_eq!(state.links.len(), 1);
        let link = state.links.values().next().unwrap();
        (Arc::clone(&link.bridge), link._ownership.is_some())
    };
    assert_eq!(
        *bridge.output_progress().await.unwrap().borrow(),
        first_cursor - 1,
        "Ready initializes durable output progress before any local ACK"
    );
    assert_eq!(has_ownership, owned);
    if retained || resume {
        let last_cursor = first_cursor + 1 + u64::from(retained);
        for cursor in first_cursor..=last_cursor {
            let update = tokio::time::timeout(Duration::from_secs(2), received.recv())
                .await
                .unwrap()
                .unwrap();
            let ConversationUpdate::RuntimeOutput { receipt, update } = update else {
                panic!("retained receipt required")
            };
            assert_eq!(receipt.source.cursor, cursor);
            if retained && cursor == last_cursor {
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
    assert_eq!(confirmations, usize::from(owned));
    let (observed, auth) = websocket_request
        .lock()
        .expect("WebSocket request record lock")
        .take()
        .unwrap();
    let (path, query) = observed.split_once('?').unwrap();
    assert_eq!(path, "/proxy/3001/runtime/agents/agent-1/conversation");
    assert_eq!(auth.as_deref(), Some("provider-secret"));
    let query: std::collections::BTreeMap<_, _> =
        url::form_urlencoded::parse(query.as_bytes()).collect();
    assert_eq!(
        query.get("outputAck").map(|value| value.as_ref()),
        Some("1")
    );
    assert_eq!(query.get("bootId").unwrap(), &"c".repeat(32));
    assert_eq!(query.get("rtOpId").unwrap(), &"a".repeat(64));
    assert_eq!(query.get("conversationId").unwrap(), "conversation-1");
    assert_eq!(
        query.get("streamId").map(|value| value.as_ref()),
        resume.then_some(stream.to_string()).as_deref()
    );
    (elapsed, confirmations)
}

pub(super) async fn reply_at(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    stream: uuid::Uuid,
    cursor: u64,
    request: &serde_json::Value,
    result: serde_json::Value,
) {
    retained_frame(
        socket,
        stream,
        cursor,
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": request["id"],
            "result": result,
        }),
    )
    .await;
}

async fn retained_frame(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    stream: uuid::Uuid,
    cursor: u64,
    value: serde_json::Value,
) {
    let mut frame = vec![0x04];
    frame.extend_from_slice(stream.as_bytes());
    frame.extend_from_slice(&cursor.to_be_bytes());
    frame.extend(serde_json::to_vec(&value).unwrap());
    socket.send(Message::Binary(frame)).await.unwrap();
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

#[tokio::test]
async fn retire_cancels_inflight_attach_agent_immediately() {
    let provider = listener().await;
    let provider_addr = provider.local_addr().unwrap();
    let runtime = listener().await;
    let runtime_addr = runtime.local_addr().unwrap();
    let provider_task = serve_endpoint(
        provider,
        serde_json::json!({ "endpoint": format!("{runtime_addr}/proxy/3001") }),
        1,
    );
    let init_received = Arc::new(tokio::sync::Notify::new());
    let init_seen = Arc::clone(&init_received);
    let runtime_task = tokio::spawn(async move {
        let (stream, _) = runtime.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        socket
            .send(Message::Text(
                serde_json::json!({
                    "t": "ready",
                    "wireVersion": 1,
                    "lanes": ["ctl", "conv"],
                    "agentId": "agent-1",
                    "outputAcknowledgement": {
                        "version": 1,
                        "streamId": uuid::Uuid::from_u128(1),
                    }
                })
                .to_string(),
            ))
            .await
            .unwrap();
        let initialize = receive_websocket_json(&mut socket).await;
        assert_eq!(initialize["method"], "initialize");
        init_seen.notify_one();
        // Hold the socket open without replying to `initialize` until client drops it.
        while let Some(Ok(_)) = socket.next().await {}
    });

    let transport = ProviderHostedControlTransport::for_retained_opensandbox(SandboxClient::new(
        format!("http://{provider_addr}"),
        "provider-secret",
    ))
    .unwrap();
    let handle = RuntimeHandle::new("runtime-1");
    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();
    let (updates, _received) = tokio::sync::mpsc::channel(8);
    let attach_transport = transport.clone();
    let attach_handle = handle.clone();
    let attach_task = tokio::spawn(async move {
        attach_transport
            .attach_agent(
                &attach_handle,
                &AgentSlot::new("agent-1"),
                7,
                "conversation-1",
                "/home/workspace/.worktrees/worktree",
                open::attachment_settings(),
                updates,
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(5), init_received.notified())
        .await
        .expect("runtime received ACP initialize");
    transport.retire(&handle).await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(2), attach_task)
        .await
        .expect("retire cancels in-flight attach_agent immediately")
        .unwrap();
    assert!(matches!(result, Err(AdapterError::Unavailable(_))));
    provider_task.await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), runtime_task)
        .await
        .expect("runtime socket closes when cancelled")
        .unwrap();
}
