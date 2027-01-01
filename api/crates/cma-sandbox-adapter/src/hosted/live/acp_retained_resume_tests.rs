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
    tokio::time::timeout(std::time::Duration::from_secs(2), serving)
        .await
        .expect("retained socket fixture must finish")
        .unwrap();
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
    for (session, current, extra_field, retry) in [
        (HELD, "none", false, true),
        (HELD, "opening", false, false),
        (HELD, "several", false, false),
        ("another-conversation", "none", false, false),
        (HELD, "none", true, false),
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
            let mut error = json!({
                "code": -32603, "message": "Internal error",
                "data": {"details": format!("Session {session} not found")}
            });
            if extra_field {
                error["data"]["other"] = json!(true);
            }
            send_json(
                &mut server,
                json!({"jsonrpc": "2.0", "id": mode["id"], "error": error}),
            )
            .await;
            if session == HELD && !extra_field {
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

fn confirmed(permission: crate::PermissionLevel) -> cma_sandbox_contract::RetainedAgentSettings {
    cma_sandbox_contract::RetainedAgentSettings {
        permission,
        model: Some("fixture-model".into()),
        reasoning_effort: crate::ReasoningEffort::XHigh,
        reopened_before_attach: false,
        restart_instructions: None,
    }
}

async fn selected_mode(server: &mut ServerSocket, expected: &str) -> serde_json::Value {
    let mode = receive_json(server).await;
    assert_eq!(mode["method"], "session/set_mode");
    assert_eq!(mode["params"], json!({"sessionId":HELD,"modeId":expected}));
    mode
}

async fn selected_model_and_effort(server: &mut ServerSocket, reported_effort: &str) {
    let model = receive_json(server).await;
    assert_eq!(model["method"], "session/set_model");
    assert_eq!(
        model["params"],
        json!({"sessionId":HELD,"modelId":"fixture-model[xhigh]"})
    );
    respond(server, &model, json!({})).await;
    let effort = receive_json(server).await;
    assert_eq!(effort["method"], "session/set_config_option");
    assert_eq!(
        effort["params"],
        json!({"sessionId":HELD,"configId":"reasoning_effort","value":"xhigh"})
    );
    respond(
        server,
        &effort,
        json!({"configOptions":[{"id":"reasoning_effort","currentValue":reported_effort}]}),
    )
    .await;
}

#[tokio::test]
async fn replacement_attach_preserves_both_confirmed_modes_without_rewriting_model_or_effort() {
    use crate::PermissionLevel::{Autonomous, Guarded};

    for (profile_mode, stored_permission, expected_mode, channel) in [
        ("agent-full-access", Some(Guarded), "read-only", true),
        ("read-only", Some(Autonomous), "agent-full-access", false),
        ("read-only", None, "read-only", true),
        ("agent-full-access", None, "agent-full-access", false),
    ] {
        let mut config = settings(Some(profile_mode), false);
        config.channel_tool = channel.then(|| channel_tool_tests::binding(Some(HELD)));
        config.retained_settings = stored_permission.map(confirmed);
        let (client, mut server) = socket_pair().await;
        send_ready(&mut server, "agent-1").await;
        let serve = async move {
            let initialize = receive_json(&mut server).await;
            assert_eq!(initialize["method"], "initialize");
            reject(&mut server, &initialize).await;
            let mode = selected_mode(&mut server, expected_mode).await;
            respond(&mut server, &mode, json!({})).await;
            if channel && stored_permission.is_none() {
                let effort = receive_json(&mut server).await;
                assert_eq!(effort["method"], "session/set_config_option");
                assert_eq!(effort["params"]["value"], "low");
                respond(
                    &mut server,
                    &effort,
                    json!({"configOptions":[{
                        "id":"reasoning_effort","currentValue":"low","options":[{"value":"low"}]
                    }]}),
                )
                .await;
            }
            no_more_requests(&mut server).await;
        };
        open_retained(config, serve, client).await.unwrap();
    }
}

#[tokio::test]
async fn missing_mode_ack_refuses_the_replacement_writer() {
    let mut config = settings(Some("agent-full-access"), false);
    config.retained_settings = Some(confirmed(crate::PermissionLevel::Guarded));
    let (client, mut server) = socket_pair().await;
    send_ready(&mut server, "agent-1").await;
    let serve = async move {
        let initialize = receive_json(&mut server).await;
        reject(&mut server, &initialize).await;
        let mode = selected_mode(&mut server, "read-only").await;
        send_json(&mut server, json!({"jsonrpc":"2.0","id":mode["id"]})).await;
        no_more_requests(&mut server).await;
    };
    assert!(matches!(
        open_retained(config, serve, client).await,
        Err(AdapterError::Unavailable(_))
    ));
}

#[tokio::test]
async fn revive_load_applies_confirmed_choices_before_returning_a_writer() {
    let mut config = configured("access");
    config.permission_mode = Some("agent-full-access".into());
    config.retained_settings = Some(confirmed(crate::PermissionLevel::Guarded));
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
        restore(&mut server, "session/resume").await;
        let mode = selected_mode(&mut server, "read-only").await;
        respond(&mut server, &mode, json!({})).await;
        selected_model_and_effort(&mut server, "xhigh").await;
        no_more_requests(&mut server).await;
    };
    open_retained(config, serve, client).await.unwrap();
}

#[tokio::test]
async fn image_reopen_restores_confirmed_choices_on_the_proven_binding() {
    let mut config = configured("access");
    config.access_tool = Some(
        access_tool_tests::binding(None)
            .with_reopened_conversation(HELD)
            .unwrap(),
    );
    let mut choices = confirmed(crate::PermissionLevel::Autonomous);
    choices.reopened_before_attach = true;
    config.retained_settings = Some(choices);
    let expected = digest(&config);
    let (client, mut server) = socket_pair().await;
    send_ready(&mut server, "agent-1").await;
    let serve = async move {
        let initialize = receive_json(&mut server).await;
        reject(&mut server, &initialize).await;
        adoption(&mut server, &expected, "", "").await;
        completion(&mut server, &expected, "").await;
        let mode = selected_mode(&mut server, "agent-full-access").await;
        respond(&mut server, &mode, json!({})).await;
        selected_model_and_effort(&mut server, "xhigh").await;
        completion(&mut server, &expected, "").await;
        no_more_requests(&mut server).await;
    };
    open_retained(config, serve, client).await.unwrap();
}

#[tokio::test]
async fn restart_retries_the_same_confirmed_mode_after_exact_session_absence() {
    let mut config = configured("access");
    config.access_tool = Some(access_tool_tests::binding(Some(HELD)));
    config.retained_settings = Some(confirmed(crate::PermissionLevel::Autonomous));
    let expected = digest(&config);
    let (client, mut server) = socket_pair().await;
    send_ready(&mut server, "agent-1").await;
    let serve = async move {
        let initialize = receive_json(&mut server).await;
        reject(&mut server, &initialize).await;
        let first = selected_mode(&mut server, "agent-full-access").await;
        send_json(
            &mut server,
            json!({"jsonrpc":"2.0","id":first["id"],
                "error":{"code":-32603,"message":"Internal error",
                    "data":{"details":format!("Session {HELD} not found")}}}),
        )
        .await;
        adoption(&mut server, &expected, "", "none").await;
        restore(&mut server, "session/resume").await;
        let retry = selected_mode(&mut server, "agent-full-access").await;
        respond(&mut server, &retry, json!({})).await;
        selected_model_and_effort(&mut server, "xhigh").await;
        no_more_requests(&mut server).await;
    };
    open_retained(config, serve, client).await.unwrap();
}

#[path = "acp_loaded_choice_tests.rs"]
mod loaded_choices;
