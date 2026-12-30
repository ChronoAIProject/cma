use super::*;
use cma_trigger::guild_shares::work::{GuildValueKind, GuildWantedAnswer, GuildWantedValue};

fn item(more: Value) -> Reply {
    let mut item = json!({"id": ITEM, "title": "Check the nightly build"});
    let more = more.as_object().cloned().unwrap_or_default();
    item.as_object_mut().unwrap().extend(more);
    reply(200, Some(JSON), item)
}

fn want(name: &str, kind: GuildValueKind, required: bool, meant: &str) -> GuildWantedValue {
    GuildWantedValue {
        name: name.into(),
        kind,
        choices: Vec::new(),
        required,
        description: meant.into(),
    }
}

async fn wanted(said: Reply) -> GuildWantedAnswer {
    let guild = Guild::answering(vec![said]).await;
    guild.client.wanted(&run(Some(held()))).await
}

#[tokio::test]
async fn what_a_work_item_asks_for_is_read_as_the_agent_that_holds_it() {
    let asked = json!([
        {"name": "amount", "type": "number", "required": true, "description": "How much"},
        {"name": "risk", "type": "choice", "choices": ["low", "high", 3], "required": false},
        {"name": "why", "type": "text", "required": "yes"},
        {"name": "paid", "type": "boolean"},
        {"name": "when", "type": "date", "required": true, "later": "not read"},
        {"type": "text"},
        "not an entry",
    ]);
    let guild = Guild::answering(vec![item(json!({"expected_values": asked}))]).await;
    let answer = guild.client.wanted(&run(Some(held()))).await;
    let GuildWantedAnswer::Listed(listed) = answer else {
        panic!("the list was read");
    };
    let mut risk = want("risk", GuildValueKind::Choice, false, "");
    risk.choices = vec!["low".into(), "high".into()];
    let expected = vec![
        want("amount", GuildValueKind::Number, true, "How much"),
        risk,
        // Only a plain yes makes a value one the work is not taken
        // without.
        want("why", GuildValueKind::Text, false, ""),
        want("paid", GuildValueKind::Boolean, false, ""),
        // A kind from a later Guild, in Guild's word for it.
        want("when", GuildValueKind::Other("date".into()), true, ""),
        // What has no name is passed on as it is. Nothing can be given
        // under it, and that is decided where the list is used.
        want("", GuildValueKind::Text, false, ""),
        want("", GuildValueKind::Other(String::new()), false, ""),
    ];
    assert!(listed == expected);

    let heard = guild.script.heard.lock().unwrap();
    let call = &heard[0];
    let address = format!("/guild/v1/workspaces/{WORKSPACE}/work-items/{ITEM}");
    assert_eq!(heard.len(), 1);
    assert_eq!(
        (&call.method, call.address.as_str()),
        (&Asked::GET, address.as_str())
    );
    assert_eq!(call.headers["acting-as"], GUILD_AGENT);
    assert_eq!(call.headers["authorization"], "Bearer synthetic-token-1");
    for unsent in ["fencing-token", "idempotency-key", "content-type"] {
        assert!(!call.headers.contains_key(unsent), "{unsent}");
    }
    assert!(call.body.is_empty());
}

#[tokio::test]
async fn a_work_item_that_asks_for_nothing_or_cannot_be_read_is_told_apart() {
    // A Guild from before work asked for values names none.
    for nothing in [
        json!({}),
        json!({"expected_values": null}),
        json!({"expected_values": []}),
    ] {
        assert!(wanted(item(nothing)).await == GuildWantedAnswer::Listed(Vec::new()));
    }
    // What is no list reads as one entry nothing can be given under.
    let odd = wanted(item(json!({"expected_values": {"name": "amount"}}))).await;
    let GuildWantedAnswer::Listed(odd) = odd else {
        panic!("the answer was read");
    };
    assert!(odd.len() == 1 && odd[0].name == "amount");
    for gone in [
        refused(403, "forbidden", json!({})),
        refused(404, "not_found", json!({})),
    ] {
        assert!(wanted(gone).await == GuildWantedAnswer::Over);
    }
    for unknown in [
        // Another work item than the one asked about.
        reply(
            200,
            Some(JSON),
            json!({"id": "wki_another", "expected_values": []}),
        ),
        reply(200, Some(JSON), "not what Guild writes"),
        reply(204, None, ""),
        reply(502, Some("text/html"), "<html>bad gateway</html>"),
        refused(429, "rate_limited", json!({})),
        refused(500, "internal", json!({})),
        refused(400, "invalid_request", json!({})),
    ] {
        assert!(wanted(unknown).await == GuildWantedAnswer::Later);
    }
}

#[tokio::test]
async fn values_leave_in_the_result_where_guild_reads_them() {
    let values = json!({"amount": 4.5, "why": "Late", "paid": null});
    let done = GuildEnding::Done {
        answer: "Done.".into(),
        values: Some(values.to_string()),
    };
    let guild = Guild::answering(vec![reply(200, Some(JSON), json!({"id": ITEM}))]).await;
    let held = run(Some(held()));
    let answer = guild.client.end(&held, "cma-end-1", &done, None).await;
    assert_eq!(answer, GuildEndAnswer::Accepted);
    let heard = guild.script.heard.lock().unwrap();
    assert_eq!(heard[0].address, run_address("submit"));
    let body: Value = serde_json::from_str(&heard[0].body).unwrap();
    let expected = json!({"result": {"summary": "Done.", "output": {"values": values}}});
    assert_eq!(body, expected);
}

#[tokio::test]
async fn a_result_guild_refuses_for_its_values_is_told_apart_from_other_refusals() {
    let done = GuildEnding::Done {
        answer: "Done.".into(),
        values: None,
    };
    let fault = |field: &str| json!({"field": field, "message": "private words of Guild"});
    let faults = |fields: &[&str]| {
        let errors: Vec<Value> = fields.iter().map(|field| fault(field)).collect();
        refused(400, "invalid_request", json!({"errors": errors}))
    };
    for (said, expected) in [
        (
            faults(&["/result/output/values/amount"]),
            GuildEndAnswer::Unvalued,
        ),
        (
            faults(&["/result/summary", "/result/output/values/why"]),
            GuildEndAnswer::Unvalued,
        ),
        (faults(&["/result/output/values"]), GuildEndAnswer::Unvalued),
        // Something else of the result, or a field that only begins the
        // same.
        (faults(&["/result/summary"]), GuildEndAnswer::Refused),
        (
            faults(&["/result/output/values_of_another_kind"]),
            GuildEndAnswer::Refused,
        ),
        (faults(&[]), GuildEndAnswer::Refused),
        // The same place under another refusal is not this one.
        (
            refused(
                409,
                "invalid_state",
                json!({"errors": [fault("/result/output/values/amount")]}),
            ),
            GuildEndAnswer::Refused,
        ),
        // Work that is over is over whatever else Guild says of it.
        (
            refused(
                409,
                "stale_fence",
                json!({"run_ended": true, "errors": [fault("/result/output/values/amount")]}),
            ),
            GuildEndAnswer::Over,
        ),
    ] {
        let guild = Guild::answering(vec![said]).await;
        let held = run(Some(held()));
        let answer = guild.client.end(&held, "cma-end-1", &done, None).await;
        assert_eq!(answer, expected);
    }
}

#[tokio::test]
async fn a_listing_says_that_the_agent_hands_in_values_only_when_it_is_to() {
    let valued = GuildListing {
        values: true,
        ..listing()
    };
    let agent_ref = GUILD_AGENT.to_owned();
    let listed_so = GuildListingAnswer::Listed { agent_ref };
    let guild = Guild::answering(vec![listed(), listed()]).await;
    assert_eq!(guild.list().await, listed_so);
    assert_eq!(guild.client.list(&valued).await, listed_so);
    {
        let heard = guild.script.heard.lock().unwrap();
        let bodies: Vec<Value> = heard
            .iter()
            .map(|call| serde_json::from_str(&call.body).unwrap())
            .collect();
        // Said of values or not, the rest of a listing is the same.
        assert!(bodies[0].get("supports").is_none());
        assert_eq!(bodies[1]["supports"], json!(["expected_values"]));
        let mut plain = bodies[1].clone();
        plain.as_object_mut().unwrap().remove("supports");
        assert_eq!(bodies[0], plain);
        for call in heard.iter() {
            let asked = (&call.method, call.address.as_str());
            assert_eq!(asked, (&Asked::PUT, agent_address().as_str()));
        }
    }

    // A Guild from before work asked for values refuses what it does not
    // know of. That is told apart, and nothing is said again here: what
    // to tell such a Guild is decided where listings are.
    let unknown = json!({"errors": [{"field": "/supports", "message": "is not a field"}]});
    let unknown = refused(400, "invalid_request", unknown);
    let guild = Guild::answering(vec![unknown.clone(), listed()]).await;
    assert_eq!(
        guild.client.list(&valued).await,
        GuildListingAnswer::NoValues
    );
    assert_eq!(guild.calls(), 1);

    // A listing that said nothing of values was not refused for them,
    // whatever the refusal names.
    let guild = Guild::answering(vec![unknown]).await;
    assert!(matches!(guild.list().await, GuildListingAnswer::Refused(_)));

    // Any other refusal of a listing that says so is what it always was.
    let member = json!({"errors": [{"field": "/owner/id", "message": "is not an active member"}]});
    let guild = Guild::answering(vec![refused(400, "invalid_request", member)]).await;
    let refusal = GuildListingRefusal::OwnerNotMember;
    assert_eq!(
        guild.client.list(&valued).await,
        GuildListingAnswer::Refused(refusal)
    );
}
