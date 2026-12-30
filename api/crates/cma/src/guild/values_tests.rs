use super::*;

#[tokio::test]
async fn values_leave_in_the_result_where_guild_reads_them() {
    let values = json!({"amount": 4.5, "why": "Late", "paid": null});
    let done = GuildEnding::Done {
        answer: "Done.".into(),
        values: Some(values.to_string()),
    };
    let used = Some(GuildTokens {
        input: 1200,
        output: 340,
    });
    let guild = Guild::answering(vec![reply(200, Some(JSON), json!({"id": ITEM}))]).await;
    let held = run(Some(held()));
    let answer = guild.client.end(&held, "cma-end-1", &done, used).await;
    assert_eq!(answer, GuildEndAnswer::Accepted);
    let heard = guild.script.heard.lock().unwrap();
    assert_eq!(heard[0].address, run_address("submit"));
    let body: Value = serde_json::from_str(&heard[0].body).unwrap();
    let expected = json!({
        "result": {"summary": "Done.", "output": {"values": values}},
        "usage": {"input_tokens": 1200, "output_tokens": 340, "spend_micros": 0},
    });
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
    let amount = "/result/output/values/amount";
    for (said, expected) in [
        (faults(&[amount]), GuildEndAnswer::Unvalued),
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
            refused(422, "a_code_from_later", json!({"errors": [fault(amount)]})),
            GuildEndAnswer::Refused,
        ),
        // Work that is over is over whatever else Guild says of it.
        (
            refused(
                409,
                "stale_fence",
                json!({"run_ended": true, "errors": [fault(amount)]}),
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
