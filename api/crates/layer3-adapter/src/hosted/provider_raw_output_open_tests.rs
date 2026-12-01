use super::*;

#[tokio::test]
#[allow(clippy::result_large_err)]
async fn open_pins_one_endpoint_and_overrides_raw_and_json_policy_both_ways() {
    for enabled in [false, true] {
        for json in [false, true] {
            open_with_raw_output_policy(enabled, json).await;
        }
    }
}

#[allow(clippy::result_large_err)]
async fn open_with_raw_output_policy(enabled: bool, json: bool) {
    let handle = RuntimeHandle::new("runtime-1");
    let (request, control_response) = super::super::open::open_fixture();
    let expected = request.clone();
    let effects = control_response.receipt.clone();

    let runtime = listener().await;
    let runtime_address = runtime.local_addr().expect("runtime address");
    let websocket_request = Arc::new(StdMutex::new(None));
    let observed_websocket = Arc::clone(&websocket_request);
    let runtime_task = tokio::spawn(async move {
        let (mut control, _) = runtime.accept().await.expect("control request accepts");
        let control_request = request_text(read_request(&mut control).await);
        let (_, body) = control_request.split_once("\r\n\r\n").unwrap();
        assert_eq!(
            serde_json::from_str::<crate::wire::v4::OpenAgentCompleteRequest>(body).unwrap(),
            expected
        );
        control
            .write_all(&json_response(&control_response))
            .await
            .expect("control response writes");
        control.shutdown().await.expect("control response closes");

        let (websocket, _) = runtime.accept().await.expect("WebSocket accepts");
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
        websocket
            .send(Message::Text(
                serde_json::json!({
                    "t": "ready", "wireVersion": 1,
                    "lanes": ["ctl", "conv"], "agentId": "agent-1",
                    "outputAcknowledgement": {"version":1,"streamId":uuid::Uuid::from_u128(33)},
                    "reattachedOutput": super::super::open::fixture_ready_boundary(uuid::Uuid::from_u128(33)),
                })
                .to_string(),
            ))
            .await
            .expect("Ready sends");
        let initialize = receive_websocket_json(&mut websocket).await;
        assert_eq!(initialize["method"], "initialize");
        answer_retained(&mut websocket, 1, &initialize, serde_json::json!({})).await;
        let session = receive_websocket_json(&mut websocket).await;
        assert_eq!(session["method"], "session/load");
        assert_eq!(
            session["params"]["sessionId"].as_str(),
            Some(control_response.receipt.conversation_id.0.as_ref())
        );
        assert_eq!(
            session["params"]["cwd"],
            control_response.receipt.resources.worktree_path
        );
        answer_retained(
            &mut websocket,
            2,
            &session,
            serde_json::json!({ "sessionId": "conversation-1" }),
        )
        .await;
        while let Some(frame) = websocket.next().await {
            match frame {
                Ok(Message::Close(_)) | Err(_) => break,
                _ => {}
            }
        }
        control_request
    });

    let provider = listener().await;
    let provider_address = provider.local_addr().expect("provider address");
    let endpoint = serde_json::json!({
        "endpoint": format!("{runtime_address}/proxy/3001"),
    });
    let provider_task = super::open_tests::serve_endpoint_twice(provider, endpoint);
    let factory: Arc<dyn CheckpointArchiveStoreFactory> = Arc::new(RecordingFactory::default());
    let transport = ProviderHostedControlTransport::new(
        SandboxClient::new(format!("http://{provider_address}"), "provider-secret"),
        factory,
    )
    .expect("transport builds")
    .with_bounded_raw_output(enabled)
    .with_retained_json(json);
    let (updates, _) = tokio::sync::mpsc::channel(4);

    transport
        .bind_runtime(&handle, "logical-sandbox")
        .await
        .unwrap();
    let mutation = crate::hosted::HostedMutation::OpenComplete(request);
    let crate::hosted::HostedMutationReceipt::OpenComplete(receipt) = transport
        .exchange_mutation(&handle, &mutation)
        .await
        .unwrap()
    else {
        panic!("expected OpenComplete receipt");
    };
    assert_eq!(receipt.receipt, effects);
    let channel = transport
        .attach_agent(
            &handle,
            &effects.resources.agent_id,
            receipt.authority_fence,
            effects.conversation_id.0.as_ref(),
            &effects.resources.worktree_path,
            HostedAgentOpenSettings {
                output_json_budget: false,
                shared_runtime_output: false,
                bounded_permission_state: false,
                coordinated_ingress: false,
                retained_json: !json,
                bounded_raw_output: !enabled,
                already_initialized_error: None,
                open_completion: None,
                context_refresh: None,
                permission_mode: None,
                own_credential: false,
                channel_tool: None,
                provider_tool: None,
                access_tool: None,
                recovered_prompt: None,
                recovered_context_sequence: None,
            },
            updates,
        )
        .await
        .expect("agent opens through concrete transport");
    assert_eq!(channel.conversation_id.as_deref(), Some("conversation-1"));
    assert_eq!(
        Some(receipt.receipt.conversation_id.0.as_ref()),
        channel.conversation_id.as_deref(),
        "attachment uses the exact runtime OpenComplete conversation"
    );
    let state = transport.state.lock().await;
    let bridge = state.links.values().next().unwrap().bridge.clone();
    drop(state);
    assert_eq!(bridge.bounded_raw_output, enabled);
    assert_eq!(bridge.json_pools.is_some(), json);
    assert_eq!(transport.state.lock().await.links.len(), 1);

    provider_task.await.expect("provider fixture completes");
    transport
        .retire(&handle)
        .await
        .expect("runtime links retire");
    assert!(transport.state.lock().await.links.is_empty());
    let control_request = runtime_task.await.expect("runtime fixture completes");
    assert!(control_request.starts_with("POST /proxy/3001/runtime/agents/open-complete HTTP/1.1"));
    assert!(control_request
        .to_ascii_lowercase()
        .contains("open-sandbox-api-key: provider-secret"));
    assert_eq!(
        websocket_request
            .lock()
            .expect("WebSocket request record lock")
            .as_ref(),
        Some(&(
            format!(
                "/proxy/3001/runtime/agents/agent-1/conversation?{}",
                super::super::open::fixture_attachment_query(&"a".repeat(64)),
            ),
            Some("provider-secret".into()),
        ))
    );
}

async fn answer_retained(
    socket: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    cursor: u64,
    request: &serde_json::Value,
    result: serde_json::Value,
) {
    let mut bytes = vec![0x04];
    bytes.extend_from_slice(uuid::Uuid::from_u128(33).as_bytes());
    bytes.extend_from_slice(&cursor.to_be_bytes());
    bytes.extend(
        serde_json::to_vec(
            &serde_json::json!({"jsonrpc":"2.0","id":request["id"],"result":result}),
        )
        .unwrap(),
    );
    socket.send(Message::Binary(bytes)).await.unwrap();
}
