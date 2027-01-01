use super::*;
use layer2_core::guild_shares::work::{GuildQuestionCaller, GuildQuestionError, GuildQuestionTool};

struct Questions;

#[async_trait::async_trait]
impl GuildQuestionTool for Questions {
    async fn ask_question(
        &self,
        caller: &GuildQuestionCaller,
        reference: &str,
        text: &str,
    ) -> Result<(), GuildQuestionError> {
        let expected = requester();
        assert_eq!(caller.agent_id, expected.agent_id);
        assert_eq!(caller.owner, expected.owner);
        assert_eq!(caller.sandbox_id, expected.sandbox_id);
        assert_eq!(caller.conversation, expected.conversation);
        assert_eq!(text, "Which build?");
        match reference {
            "current" => Ok(()),
            "limited" => Err(GuildQuestionError::Limit),
            "waiting" => Err(GuildQuestionError::AccessOpen),
            _ => Err(GuildQuestionError::OutsideTurn),
        }
    }
}

#[tokio::test]
async fn guild_question_tool_requires_auth_and_names_refusals_without_echoing_text() {
    let stub = Stub::new(false);
    let app = agent_platform_tools_router(
        PROBLEMS,
        stub.clone(),
        stub.clone(),
        None,
        None,
        "",
        None,
        Some(Arc::new(Questions)),
    );
    let list = rpc("tools/list", json!({}));
    let listed = body(app.clone().oneshot(request(&stub, &list)).await.unwrap()).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    let tool = tools.iter().find(|t| t["name"] == "guild_ask").unwrap();
    assert_eq!(tool["inputSchema"]["required"], json!(["turn", "question"]));
    assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    assert_eq!(
        tool["inputSchema"]["properties"].as_object().unwrap().len(),
        2
    );
    let ask = |args| rpc("tools/call", json!({"name":"guild_ask","arguments":args}));
    let call = |turn: &str| ask(json!({"turn":turn,"question":"Which build?"}));
    let pending = app
        .clone()
        .oneshot(request(&stub, &call("current")))
        .await
        .unwrap();
    assert!(!pending.status().is_success());
    stub.confirmed.store(true, Ordering::SeqCst);
    for (turn, status) in [
        ("current", "posted"),
        ("owner", "guild_turn_required"),
        ("limited", "guild_question_limit"),
        ("waiting", "guild_access_pending"),
    ] {
        let value = body(
            app.clone()
                .oneshot(request(&stub, &call(turn)))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(value["result"]["structuredContent"]["status"], status);
        assert_eq!(value["result"]["isError"], turn != "current");
        assert!(!value.to_string().contains("Which build?"));
    }
    let bad = ask(json!({"turn":"current","question":"Which build?","ticket":"another"}));
    let rejected = body(app.oneshot(request(&stub, &bad)).await.unwrap()).await;
    assert_eq!(rejected["error"]["code"], -32602);
    let disabled = body(
        stub.router()
            .oneshot(request(&stub, &call("owner")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        disabled["result"]["structuredContent"]["status"],
        "guild_turn_required"
    );
    assert!(stub.proposals.lock().unwrap().is_empty());
}
