use super::*;
use serde_json::json;

const HELD: &str = "held-conversation";

async fn open_retained(
    config: HostedAgentOpenSettings,
    serve: impl std::future::Future<Output = ()> + Send + 'static,
    client: Socket,
) -> crate::Result<()> {
    let serving = tokio::spawn(serve);
    let (updates, _receiver) = mpsc::channel(8);
    let result = Bridge::open(
        client,
        "agent-1",
        "/workspace".into(),
        config,
        Some(HELD.into()),
        updates,
    )
    .await;
    let result = match result {
        Ok(opened) => {
            assert_eq!(opened.channel.conversation_id.as_deref(), Some(HELD));
            stop(opened).await;
            Ok(())
        }
        Err(error) => Err(error),
    };
    serving.await.unwrap();
    result
}

async fn no_more_requests(server: &mut ServerSocket) {
    while let Some(Ok(frame)) = server.next().await {
        assert!(
            !matches!(frame, Message::Binary(_)),
            "unexpected ACP request"
        );
    }
}

async fn restore(server: &mut ServerSocket, method: &str) {
    let request = receive_json(server).await;
    assert_eq!(request["method"], method);
    assert_eq!(request["params"]["sessionId"], HELD);
    assert_eq!(request["params"]["cwd"], "/workspace");
    assert_eq!(request["params"]["mcpServers"][0]["name"], "cma_access");
    respond(server, &request, json!({})).await;
}

#[tokio::test]
async fn fresh_bridge_negotiates_history_free_resume_or_legacy_load() {
    for (capability, method) in [
        (json!({"resume": {}}), "session/resume"),
        (json!({}), "session/load"),
        (json!({"resume": false}), "session/load"),
    ] {
        let (client, mut server) = socket_pair().await;
        send_ready(&mut server, "agent-1").await;
        let serve = async move {
            let request = receive_json(&mut server).await;
            respond(
                &mut server,
                &request,
                json!({"agentCapabilities":{
                    "mcpCapabilities":{"http":true}, "sessionCapabilities": capability
                }}),
            )
            .await;
            restore(&mut server, method).await;
            settings_only(&mut server, "access").await;
            no_more_requests(&mut server).await;
        };
        open_retained(configured("access"), serve, client)
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn interrupted_initialize_restores_only_the_exact_missing_idle_session_once() {
    for (session, current, retry) in [
        (HELD, "none", true),
        (HELD, "opening", false),
        (HELD, "several", false),
        ("another-conversation", "none", false),
    ] {
        let mut config = configured("access");
        config.access_tool = Some(access_tool_tests::binding(Some(HELD)));
        let expected = digest(&config);
        let (client, mut server) = socket_pair().await;
        send_ready(&mut server, "agent-1").await;
        let serve = async move {
            let initialize = receive_json(&mut server).await;
            reject(&mut server, &initialize).await;
            let mode = receive_json(&mut server).await;
            assert_eq!(mode["method"], "session/set_mode");
            send_json(
                &mut server,
                json!({
                    "jsonrpc":"2.0", "id":mode["id"],
                    "error":{"code":-32603, "message":"Internal error",
                        "data":{"details":format!("Session {session} not found")}}
                }),
            )
            .await;
            if session == HELD {
                adoption(&mut server, &expected, "", current).await;
            }
            if retry {
                restore(&mut server, "session/resume").await;
                settings_only(&mut server, "access").await;
            }
            no_more_requests(&mut server).await;
        };
        assert_eq!(open_retained(config, serve, client).await.is_ok(), retry);
    }
}

#[tokio::test]
async fn reopened_bridge_never_closes_a_still_opening_session() {
    let mut config = configured("access");
    config.access_tool = Some(
        access_tool_tests::binding(None)
            .with_reopened_conversation(HELD)
            .unwrap(),
    );
    let expected = digest(&config);
    let (client, mut server) = socket_pair().await;
    send_ready(&mut server, "agent-1").await;
    let serve = async move {
        let initialize = receive_json(&mut server).await;
        reject(&mut server, &initialize).await;
        adoption(&mut server, &expected, "", "opening").await;
        no_more_requests(&mut server).await;
    };
    assert!(matches!(
        open_retained(config, serve, client).await,
        Err(AdapterError::Unavailable(_))
    ));
}

#[tokio::test]
async fn resume_only_falls_back_when_the_method_is_absent() {
    for (response, fallback) in [
        (
            json!({"error":{"code":-32601,"message":"Method not found"}}),
            true,
        ),
        (
            json!({"error":{"code":-32603,"message":"Internal error"}}),
            false,
        ),
        (json!({"result":{"sessionId":"other-conversation"}}), false),
    ] {
        let (client, mut server) = socket_pair().await;
        send_ready(&mut server, "agent-1").await;
        let serve = async move {
            let initialize = receive_json(&mut server).await;
            respond(
                &mut server,
                &initialize,
                json!({"agentCapabilities":{
                    "mcpCapabilities":{"http":true},"sessionCapabilities":{"resume":{}}
                }}),
            )
            .await;
            let request = receive_json(&mut server).await;
            assert_eq!(request["method"], "session/resume");
            let mut reply = response;
            reply["jsonrpc"] = json!("2.0");
            reply["id"] = request["id"].clone();
            send_json(&mut server, reply).await;
            if fallback {
                restore(&mut server, "session/load").await;
                settings_only(&mut server, "access").await;
            }
            no_more_requests(&mut server).await;
        };
        assert_eq!(
            open_retained(configured("access"), serve, client)
                .await
                .is_ok(),
            fallback
        );
    }
}

#[tokio::test]
async fn reopened_bridge_reuses_proven_binding_without_another_close_or_load() {
    let mut config = configured("access");
    config.access_tool = Some(
        access_tool_tests::binding(None)
            .with_reopened_conversation(HELD)
            .unwrap(),
    );
    let expected = digest(&config);
    let (client, mut server) = socket_pair().await;
    send_ready(&mut server, "agent-1").await;
    let serve = async move {
        let initialize = receive_json(&mut server).await;
        reject(&mut server, &initialize).await;
        adoption(&mut server, &expected, "", "").await;
        completion(&mut server, &expected, "").await;
        settings_only(&mut server, "access").await;
        completion(&mut server, &expected, "").await;
        no_more_requests(&mut server).await;
    };
    open_retained(config, serve, client).await.unwrap();
}
