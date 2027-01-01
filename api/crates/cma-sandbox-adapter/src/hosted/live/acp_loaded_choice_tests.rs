use super::*;

#[tokio::test]
async fn loaded_model_catalogue_refusal_is_retried_once_then_owner_can_change_model() {
    for (recover_on_second_try, restarting) in [(false, false), (true, false), (false, true)] {
        let mut config = configured("access");
        config.permission_mode = Some("agent-full-access".into());
        let mut choices = confirmed(crate::PermissionLevel::Guarded);
        if restarting {
            config.access_tool = Some(access_tool_tests::binding(Some(HELD)));
            choices.reopened_before_attach = true;
            choices.restart_instructions = Some("Use concise replies.".into());
        }
        config.retained_settings = Some(choices);
        let (client, mut server) = socket_pair().await;
        send_ready(&mut server, "agent-1").await;
        let (updates, _receiver) = mpsc::channel(8);
        let serve =
            async {
                let initialize = receive_json(&mut server).await;
                if restarting {
                    reject(&mut server, &initialize).await;
                } else {
                    respond(
                        &mut server,
                        &initialize,
                        json!({"agentCapabilities":{
                            "mcpCapabilities":{"http":true},"sessionCapabilities":{"resume":{}}
                        }}),
                    )
                    .await;
                    restore(&mut server, "session/resume").await;
                }
                let mode = selected_mode(&mut server, "read-only").await;
                respond(&mut server, &mode, json!({})).await;
                for accepted in [false, recover_on_second_try] {
                    let model = receive_json(&mut server).await;
                    assert_eq!(model["method"], "session/set_model");
                    assert_eq!(model["params"]["modelId"], "fixture-model[xhigh]");
                    if accepted {
                        respond(&mut server, &model, json!({})).await;
                    } else {
                        send_json(
                            &mut server,
                            json!({"jsonrpc":"2.0","id":model["id"],"error":{
                                "code":-32603,"message":"Internal error",
                                "data":{"details":"Unknown model fixture-model[xhigh]"}
                            }}),
                        )
                        .await;
                    }
                }
                if recover_on_second_try {
                    let effort = receive_json(&mut server).await;
                    assert_eq!(effort["method"], "session/set_config_option");
                    assert_eq!(effort["params"]["value"], "xhigh");
                    respond(
                        &mut server,
                        &effort,
                        json!({"configOptions":[{"id":"reasoning_effort","currentValue":"xhigh"}]}),
                    )
                    .await;
                }
                if restarting {
                    use sha2::{Digest, Sha256};
                    let support = receive_json(&mut server).await;
                    assert_eq!(support["method"], "cma/agent-instructions");
                    assert_eq!(support["params"]["action"], "support");
                    respond(
                        &mut server,
                        &support,
                        json!({"supported": true, "version": 1}),
                    )
                    .await;
                    let apply = receive_json(&mut server).await;
                    assert_eq!(apply["method"], "cma/agent-instructions");
                    assert_eq!(apply["params"]["action"], "apply");
                    assert_eq!(apply["params"]["systemPrompt"], "Use concise replies.");
                    respond(&mut server, &apply, json!({
                    "applied": true,
                    "sessionId": HELD,
                    "sha256": format!("{:x}", Sha256::digest("Use concise replies.".as_bytes()))
                })).await;
                }
            };
        let (opened, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(
                Bridge::open(
                    client,
                    "agent-1",
                    "/workspace".into(),
                    config,
                    Some(HELD.into()),
                    updates
                ),
                serve
            )
        })
        .await
        .expect("load and restore handshake must finish");
        let opened = opened.expect("the acknowledged permission is sufficient to attach");
        assert_eq!(
            opened.channel.input.restored_choices(),
            if recover_on_second_try {
                cma_sandbox_contract::RetainedChoiceRestore::Applied
            } else {
                cma_sandbox_contract::RetainedChoiceRestore::ModelAndEffortRefused
            }
        );
        let update = opened.channel.input.send(ConversationInput::Configure {
            model: "owner-replacement".into(),
            permission: crate::PermissionLevel::Guarded,
            reasoning_effort: crate::ReasoningEffort::High,
            system_prompt: None,
        });
        let confirm = async {
            let model = receive_json(&mut server).await;
            assert_eq!(model["method"], "session/set_model");
            assert_eq!(model["params"]["modelId"], "owner-replacement[high]");
            respond(&mut server, &model, json!({})).await;
            let effort = receive_json(&mut server).await;
            assert_eq!(effort["method"], "session/set_config_option");
            respond(
                &mut server,
                &effort,
                json!({"configOptions":[{"id":"reasoning_effort","currentValue":"high"}]}),
            )
            .await;
            let mode = selected_mode(&mut server, "read-only").await;
            respond(&mut server, &mode, json!({})).await;
        };
        let (result, ()) = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            tokio::join!(update, confirm)
        })
        .await
        .expect("owner must be able to apply a replacement model");
        result.unwrap();
        stop(opened).await;
    }
}

#[tokio::test]
async fn loaded_choices_retry_old_and_new_error_replies_but_require_an_acknowledgement() {
    use cma_sandbox_contract::RetainedChoiceRestore::{EffortRefused, ModelAndEffortRefused};
    for (source, error, expected, use_retry_on_model) in [
        (
            "session/set_model",
            Some(
                json!({"code":-32603,"message":"Internal error","data":{"details":"Unsupported reasoning effort xhigh for fixture-model"}}),
            ),
            Some(ModelAndEffortRefused),
            false,
        ),
        (
            "session/set_config_option",
            Some(json!({"code":-32602,"message":"Invalid params"})),
            Some(EffortRefused),
            false,
        ),
        (
            "session/set_config_option",
            Some(
                json!({"code":-32602,"message":"Invalid params","data":{"details":"Unsupported reasoning effort: xhigh"}}),
            ),
            Some(EffortRefused),
            false,
        ),
        (
            "session/set_config_option",
            Some(json!({"code":-32602,"message":"Invalid params"})),
            Some(EffortRefused),
            true,
        ),
        ("session/set_model", None, None, false),
    ] {
        let mut config = configured("access");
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
            let mut model = receive_json(&mut server).await;
            assert_eq!(model["method"], "session/set_model");
            if use_retry_on_model {
                send_json(&mut server, json!({"jsonrpc":"2.0","id":model["id"],"error":{"code":-32603,"message":"Internal error"}})).await;
                let retry = receive_json(&mut server).await;
                assert_eq!(retry["method"], model["method"]);
                assert_eq!(retry["params"], model["params"]);
                model = retry;
            }
            let refused = if source == "session/set_config_option" {
                respond(&mut server, &model, json!({})).await;
                receive_json(&mut server).await
            } else {
                model
            };
            assert_eq!(refused["method"], source);
            if let Some(error) = error {
                send_json(
                    &mut server,
                    json!({"jsonrpc":"2.0","id":refused["id"],"error":error}),
                )
                .await;
                if !use_retry_on_model {
                    let retry = receive_json(&mut server).await;
                    assert_eq!(retry["method"], source);
                    assert_eq!(retry["params"], refused["params"]);
                    send_json(
                        &mut server,
                        json!({"jsonrpc":"2.0","id":retry["id"],"error":error}),
                    )
                    .await;
                }
            } else {
                send_json(&mut server, json!({"jsonrpc":"2.0","id":refused["id"]})).await;
            }
            no_more_requests(&mut server).await;
        };
        let serving = tokio::spawn(serve);
        let (updates, _receiver) = mpsc::channel(8);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            Bridge::open(
                client,
                "agent-1",
                "/workspace".into(),
                config,
                Some(HELD.into()),
                updates,
            ),
        )
        .await
        .expect("the returned error must settle the handshake");
        if let Some(expected) = expected {
            let opened = result.expect("an error reply still permits the confirmed channel");
            assert_eq!(opened.channel.input.restored_choices(), expected);
            stop(opened).await;
        } else {
            assert!(
                matches!(result, Err(AdapterError::Unavailable(_))),
                "{source}: a response without an acknowledgement must fail the attach"
            );
        }
        tokio::time::timeout(std::time::Duration::from_secs(2), serving)
            .await
            .expect("fixture closes its connection")
            .unwrap();
    }
}
