use cma_auth::SecretValue;
use cma_sandbox_ops::suggestions::HttpSuggestionGenerator;
use layer2_core::{
    sandbox::{agent_io::AnswerContext, suggestions::*},
    AgentId, SubjectId,
};
use serde_json::{json, Value};

async fn generate(response: Value) -> Result<SuggestionGeneration, SuggestionFailure> {
    let fixture = axum::Router::new().route(
        "/v1/responses",
        axum::routing::post(move || async move { axum::Json(response) }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, fixture).await.unwrap() });
    let generator = HttpSuggestionGenerator::new(
        &format!("http://{address}"),
        "fixture-model",
        SecretValue::new("fixture-suggestion-bearer".into()),
        None,
    )
    .unwrap();
    let work = SuggestionWork {
        id: "fixture-work".into(),
        owner: SubjectId::new("fixture-owner"),
        agent_id: AgentId::generate(),
        scope: AnswerContext {
            turn_sequence: 1,
            answer_sequence: 2,
        },
        completed_sequence: 3,
        strategy_version: STRATEGY_VERSION.into(),
        authority: "fixture-authority".into(),
        status: SuggestionStatus::Running,
        context: SuggestionContext {
            goal: "fixture goal".into(),
            answer: "fixture answer".into(),
            confirmed_resources: Vec::new(),
        },
        set: None,
        created_at_ms: 0,
        started_at_ms: Some(0),
        deadline_ms: Some(15_000),
        observation: None,
    };
    let result = generator.generate(&work).await;
    server.abort();
    result
}

fn message(text: &str) -> Value {
    json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text}]})
}

fn response(output: Vec<Value>) -> Value {
    json!({
        "status":"completed", "output":output, "model":"returned-model",
        "usage":{
            "input_tokens":11, "input_tokens_details":{"cached_tokens":2}, "output_tokens":7,
            "cost":{"currency":"USD","amount":"1.25"}
        }
    })
}

#[tokio::test]
async fn suggestion_response_selects_the_unique_message() {
    let reasoning = json!({"type":"reasoning", "content":[{"type":"output_text","text":"ignore"}]});
    let result = generate(response(vec![
        reasoning.clone(),
        message("selected"),
        reasoning.clone(),
    ]))
    .await
    .unwrap();
    assert_eq!(result.output, "selected");

    for output in [
        vec![reasoning],
        vec![message("first"), message("second")],
        vec![message("first"), json!({"type":"function_call"})],
        vec![json!({"type":"Message"}), message("first")],
        vec![json!(null), message("first")],
    ] {
        assert!(matches!(
            generate(response(output)).await,
            Err(SuggestionFailure::InvalidResponse)
        ));
    }
}

#[tokio::test]
async fn suggestion_response_preserves_text_usage_and_rejects_bad_envelopes() {
    let exact = "é".repeat(2048);
    let mut envelope = response(vec![message(&exact)]);
    envelope["model"] = json!("é".repeat(64));
    envelope["usage"]["cost"]["amount"] = json!("0".repeat(32));
    let result = generate(envelope.clone()).await.unwrap();
    assert_eq!(result.output, exact);
    assert_eq!(
        result.usage,
        SuggestionUsage {
            model: Some("é".repeat(64)),
            input_tokens: Some(11),
            cached_input_tokens: Some(2),
            output_tokens: Some(7),
            cost: Some(ReportedSuggestionCost {
                amount: "0".repeat(32),
                currency: "USD".into()
            }),
        }
    );

    let mut misplaced = envelope.clone();
    misplaced["usage"]["cost"]["currency"] = json!("EUR");
    misplaced["model"] = json!("é".repeat(65));
    misplaced["usage"]["input_tokens"] = json!(-1);
    misplaced["usage"]["input_tokens_details"]["cached_tokens"] = json!("2");
    let result = generate(misplaced).await.unwrap();
    assert_eq!(
        result.usage,
        SuggestionUsage {
            output_tokens: Some(7),
            ..Default::default()
        }
    );
    for amount in ["-1", "NaN", "1e999", &"0".repeat(33)] {
        let mut invalid_cost = envelope.clone();
        invalid_cost["usage"]["cost"]["amount"] = json!(amount);
        assert_eq!(generate(invalid_cost).await.unwrap().usage.cost, None);
    }

    let mut refused = envelope.clone();
    refused["error"] = json!({"type":"failed"});
    assert!(matches!(
        generate(refused).await,
        Err(SuggestionFailure::InvalidResponse)
    ));
    envelope["output"][0]["content"][0]["text"] = json!(format!("{exact}x"));
    assert!(matches!(
        generate(envelope).await,
        Err(SuggestionFailure::InvalidResponse)
    ));
    for output in [
        json!([{"type":"message","role":"user","content":[{"type":"output_text","text":"a"}]}]),
        json!([{"type":"message","role":"assistant","content":[{"type":"text","text":"a"}]}]),
        json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":1}]}]),
        json!([{"type":"message","role":"assistant","content":[{"type":"output_text","text":"a"},{"type":"output_text","text":"b"}]}]),
        json!({"type":"message"}),
    ] {
        let mut invalid = response(Vec::new());
        invalid["output"] = output;
        assert!(matches!(
            generate(invalid).await,
            Err(SuggestionFailure::InvalidResponse)
        ));
    }
}

#[test]
fn suggestion_cost_parse_rule() {
    use cma_sandbox_ops::suggestion_response_rules::suggestion_cost_text;

    let exact = "0".repeat(32);
    let too_long = "0".repeat(33);
    assert_eq!(suggestion_cost_text(Some("USD"), Some(&exact)), Some(exact.as_str()));
    assert_eq!(suggestion_cost_text(Some("USD"), Some(&too_long)), None);
    assert_eq!(suggestion_cost_text(Some("EUR"), Some(&exact)), None);
    assert_eq!(suggestion_cost_text(Some("usd"), Some(&exact)), None);
    assert_eq!(suggestion_cost_text(Some("USD"), None), None);
}

#[tokio::test]
async fn suggestion_cost_value_rule() {
    for (amount, expected) in [
        ("-0.00", Some("-0.00")),
        ("+0.00", Some("+0.00")),
        ("4.94e-324", Some("4.94e-324")),
        ("-4.94e-324", None),
        ("1.7976931348623157e308", Some("1.7976931348623157e308")),
        ("-1", None),
        ("inf", None),
        ("-inf", None),
        ("NaN", None),
        ("not a number", None),
    ] {
        let mut envelope = response(vec![message("selected")]);
        envelope["usage"]["cost"]["amount"] = json!(amount);
        let observed = generate(envelope).await.unwrap().usage.cost;
        assert_eq!(observed.as_ref().map(|cost| cost.amount.as_str()), expected);
        if let Some(cost) = observed {
            assert_eq!(cost.currency, "USD");
        }
    }
}
