use super::*;
use layer2_core::guild_shares::work::{
    GuildQuestionCaller, GuildValueFault as Fault, GuildValuesError as Error, GuildValuesTaken,
    GuildValuesTool,
};
use serde_json::Map;

/// What a turn gives in these tests. None of it is said back.
const GIVEN: &str = "a private reason";

struct Values;

#[async_trait::async_trait]
impl GuildValuesTool for Values {
    async fn give_values(
        &self,
        caller: &GuildQuestionCaller,
        reference: &str,
        given: &Map<String, Value>,
    ) -> Result<GuildValuesTaken, Error> {
        let expected = requester();
        assert_eq!(caller.agent_id, expected.agent_id);
        assert_eq!(caller.owner, expected.owner);
        assert_eq!(caller.sandbox_id, expected.sandbox_id);
        assert_eq!(caller.conversation, expected.conversation);
        assert_eq!(given.get("why"), Some(&json!(GIVEN)));
        let unfit = |last, stands| {
            let faults = vec![
                Fault::Required("amount".into()),
                Fault::Choice("level".into()),
            ];
            Err(Error::Unfit {
                faults,
                last,
                stands,
            })
        };
        match reference {
            "current" => Ok(GuildValuesTaken::default()),
            "more" => Ok(GuildValuesTaken {
                unasked: (0..12)
                    .map(|n| format!("extra \"{n}\" {}", "x".repeat(80)))
                    .collect(),
            }),
            "unfit" => unfit(false, false),
            "last" => unfit(true, true),
            "credential" => Err(Error::Unfit {
                faults: vec![Fault::Credential("why".into())],
                last: false,
                stands: false,
            }),
            "closed" => Err(Error::Closed),
            "asked" => Err(Error::Asked),
            "none" => Err(Error::NotWanted),
            "unchecked" => Err(Error::Screen { stands: true }),
            "ended" => Err(Error::GrantEnded),
            "lost" => Err(Error::Lost),
            "later" => Err(Error::Unavailable),
            _ => Err(Error::OutsideTurn),
        }
    }
}

fn app(stub: &Arc<Stub>) -> Router {
    agent_platform_tools_router(
        PROBLEMS,
        stub.clone(),
        stub.clone(),
        None,
        None,
        "",
        None,
        None,
        Some(Arc::new(Values)),
    )
}

fn give(turn: &str) -> Value {
    let args = json!({"turn":turn,"values":{"why":GIVEN}});
    rpc(
        "tools/call",
        json!({"name":"guild_values","arguments":args}),
    )
}

#[tokio::test]
async fn guild_values_tool_requires_auth_and_names_what_does_not_fit_without_echoing_values() {
    let stub = Stub::new(false);
    let app = app(&stub);
    let list = rpc("tools/list", json!({}));
    let listed = body(app.clone().oneshot(request(&stub, &list)).await.unwrap()).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    let tool = tools.iter().find(|t| t["name"] == "guild_values").unwrap();
    assert_eq!(tool["inputSchema"]["required"], json!(["turn", "values"]));
    assert_eq!(tool["inputSchema"]["additionalProperties"], false);
    let properties = tool["inputSchema"]["properties"].as_object().unwrap();
    assert_eq!(properties.len(), 2);
    assert_eq!(properties["values"]["type"], "object");
    // The tool for questions is another one, and is not listed with it.
    assert!(tools.iter().all(|t| t["name"] != "guild_ask"));

    let pending = app.clone().oneshot(request(&stub, &give("current")));
    assert!(!pending.await.unwrap().status().is_success());
    stub.confirmed.store(true, Ordering::SeqCst);
    let said = |turn: &'static str| {
        let (app, stub) = (app.clone(), stub.clone());
        async move {
            let value = body(app.oneshot(request(&stub, &give(turn))).await.unwrap()).await;
            assert!(!value.to_string().contains(GIVEN), "{turn}");
            let result = &value["result"];
            assert_eq!(
                result["isError"],
                !matches!(turn, "current" | "more"),
                "{turn}"
            );
            let status = result["structuredContent"]["status"].as_str().unwrap();
            let text = result["content"][0]["text"].as_str().unwrap();
            (status.to_owned(), text.to_owned())
        }
    };
    for (turn, status) in [
        ("current", "recorded"),
        ("more", "recorded"),
        ("unfit", "guild_values_unfit"),
        ("last", "guild_values_unfit"),
        ("credential", "guild_values_unfit"),
        ("closed", "guild_values_closed"),
        ("asked", "guild_values_after_question"),
        ("none", "guild_values_not_wanted"),
        ("unchecked", "guild_values_withheld"),
        ("ended", "guild_grant_ended"),
        ("lost", "guild_run_lost"),
        ("later", "guild_values_unavailable"),
        ("owner", "guild_turn_required"),
    ] {
        assert_eq!(said(turn).await.0, status, "{turn}");
    }

    // A set that was taken says nothing of names unless some were left
    // out. Those are named, as many as fit, cut short and quoted.
    let (_, plain) = said("current").await;
    assert!(plain.starts_with("Values recorded.") && !plain.contains("Not sent"));
    let (_, more) = said("more").await;
    assert!(more.contains("Not sent, because the task does not ask for them:"));
    assert!(more.contains("\"extra \\\"0\\\" ") && more.ends_with(", and 2 more."));
    assert!(more.contains("\"9\\\"") && !more.contains("\"10\\\""));
    assert!(!more.contains(&"x".repeat(64)));

    // What does not fit is said by name, and what comes next with it.
    let (_, unfit) = said("unfit").await;
    assert!(unfit.starts_with("This set was not recorded. `amount` is required"));
    assert!(unfit.contains("`level` must be exactly one of the choices the task lists."));
    assert!(unfit.contains("call guild_values once more") && !unfit.contains("still stands"));
    let (_, last) = said("last").await;
    assert!(last.contains("No further values are taken in this turn."));
    assert!(last.ends_with("The set recorded earlier in this turn still stands."));
    // A value that looks like a credential is named. Nothing says what
    // in it does, or where.
    let (_, credential) = said("credential").await;
    assert!(credential.contains("`why` contains what looks like a credential. Remove it."));

    let extra = json!({"turn":"current","values":{"why":GIVEN},"ticket":"another"});
    let listed = json!({"turn":"current","values":[GIVEN]});
    for bad in [extra, listed] {
        let bad = rpc("tools/call", json!({"name":"guild_values","arguments":bad}));
        let rejected = body(app.clone().oneshot(request(&stub, &bad)).await.unwrap()).await;
        assert_eq!(rejected["error"]["code"], -32602);
        assert!(!rejected.to_string().contains(GIVEN));
    }
    // Where no Guild work is done, the tool is not listed and takes
    // nothing.
    let off = stub.router();
    let listed = body(off.clone().oneshot(request(&stub, &list)).await.unwrap()).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().all(|t| t["name"] != "guild_values"));
    let disabled = body(off.oneshot(request(&stub, &give("current"))).await.unwrap()).await;
    let status = &disabled["result"]["structuredContent"]["status"];
    assert_eq!(status, "guild_turn_required");
    assert!(stub.proposals.lock().unwrap().is_empty());
}
