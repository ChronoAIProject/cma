use super::*;
use crate::{
    ingress::routing_plan::fixture,
    providers::{parse_event, SseFrame},
};
use serde_json::json;

struct SyntheticVerifier;
impl ExecutionReceiptVerifier for SyntheticVerifier {
    fn verify(&self, scope: &ExecutionScope, terminal: &Value) -> Option<ExecutionReceipt> {
        let handoff = terminal.get("synthetic_handoff")?;
        let mut binding = scope.clone();
        binding.event_id = handoff.get("event")?.as_str()?.into();
        binding.consumer_id = handoff.get("consumer")?.as_str()?.into();
        binding.provider = handoff.get("provider")?.as_str()?.into();
        binding.channel_record_id = handoff.get("record")?.as_str()?.into();
        binding.response_id = handoff.get("response")?.as_str()?.into();
        Some(ExecutionReceipt {
            scope: binding,
            reference: handoff.get("executor")?.as_str()?.into(),
        })
    }
}

fn decode(value: &Value) -> ResponsesEvent {
    parse_event(&SseFrame {
        event: None,
        data: value.to_string(),
        id: None,
        retry: None,
    })
    .unwrap()
}

#[test]
fn nyxbot_execution_receipt_requires_enabled_registration_and_exact_terminal_binding() {
    let scope = ExecutionScope {
        provider: "nyxbot".into(),
        channel_record_id: "fixture-record".into(),
        event_id: "fixture-event".into(),
        consumer_id: "default".into(),
        response_id: "fixture-response".into(),
        command_id: Some("fixture-command".into()),
    };
    let fixture: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/nyxbot-execution-receipt-v1.json"
    ))
    .unwrap();
    let frame = fixture["terminal"].clone();
    let request: ExecutionCommandBinding =
        ExecutionCommandBinding::deserialize(&fixture["execution_binding"]).unwrap();
    assert_eq!(
        json!(request),
        frame["response"]["nyxbot_execution_receipt"]["command_binding"]
    );
    assert!(ExecutionVerifiers::configured(false)
        .verifier("nyxbot")
        .is_none());
    let enabled = ExecutionVerifiers::configured(true);
    assert!(enabled.verifier("cma_codex").is_none());
    let verifier = enabled.verifier("nyxbot").unwrap();
    let verify = |frame: &Value| verified_change(verifier, &scope, &decode(frame));
    assert!(verify(&frame).is_some());
    for mutate in [
        (|scope: &mut ExecutionScope| scope.provider = "cma_codex".into())
            as fn(&mut ExecutionScope),
        |scope| scope.channel_record_id = "other-record".into(),
        |scope| scope.event_id = "other-event".into(),
        |scope| scope.consumer_id = "other-consumer".into(),
        |scope| scope.response_id = "other-response".into(),
        |scope| scope.command_id = Some("other-command".into()),
        |scope| scope.command_id = None,
    ] {
        let mut different = scope.clone();
        mutate(&mut different);
        assert!(
            verifier.verify(&different, &frame["response"]).is_none(),
            "{different:?}"
        );
    }

    let mut absent = frame.clone();
    absent["response"]
        .as_object_mut()
        .unwrap()
        .remove("nyxbot_execution_receipt");
    assert!(verify(&absent).is_none());

    for (pointer, invalid) in [
        ("/response/status", json!("in_progress")),
        ("/response/status", json!("failed")),
        ("/response/status", json!("cancelled")),
        ("/response/id", json!("different-response")),
        (
            "/response/nyxbot_execution_receipt/command_binding/version",
            json!(2),
        ),
        (
            "/response/nyxbot_execution_receipt/response_id",
            json!("different-response"),
        ),
        (
            "/response/nyxbot_execution_receipt/command_binding/event_id",
            json!("different-event"),
        ),
        (
            "/response/nyxbot_execution_receipt/command_binding/command_id",
            json!("different-command"),
        ),
        (
            "/response/nyxbot_execution_receipt/executor_reference",
            json!("worker.example"),
        ),
        (
            "/response/nyxbot_execution_receipt/executor_reference",
            json!(format!("nyxexec_{}", "a".repeat(33))),
        ),
    ] {
        let mut conflicting = frame.clone();
        *conflicting.pointer_mut(pointer).unwrap() = invalid;
        assert!(verify(&conflicting).is_none(), "accepted invalid {pointer}");
    }
    let mut unknown_field = frame.clone();
    unknown_field["response"]["nyxbot_execution_receipt"]["host"] = json!("worker.example");
    assert!(verify(&unknown_field).is_none());
}

#[test]
fn only_terminal_handoff_with_matching_response_and_scope_qualifies() {
    let request = fixture::request(|_| {}, fixture::message("synthetic message"));
    let frame = json!({
        "type": "response.completed",
        "response_id": "response-one",
        "response": {
            "id": "response-one",
            "conversation": {"id": "native-provider-agent"},
            "synthetic_handoff": {
                "event": request.activity.event_id.as_str(),
                "record": request.channel.definition.record_id.as_str(),
                "consumer": "default",
                "provider": "cma_codex",
                "response": "response-one",
                "admitted_by": "provider-admission-worker",
                "executor": "terminal-provider-executor"
            }
        }
    });
    let verify = |frame: &Value| {
        observe(
            Some(&SyntheticVerifier),
            &request,
            "cma_codex",
            Some("response-one"),
            &decode(frame),
        )
    };
    assert!(verify(&frame).is_some());
    assert!(observe(
        None,
        &request,
        "cma_codex",
        Some("response-one"),
        &decode(&frame)
    )
    .is_none());
    assert!(observe(
        Some(&SyntheticVerifier),
        &request,
        "cma_codex",
        None,
        &decode(&frame)
    )
    .is_none());
    for (pointer, invalid) in [
        ("/type", json!("response.created")),
        ("/response_id", json!("different-wire-response")),
        ("/response/id", json!("different-snapshot-response")),
        (
            "/response/synthetic_handoff/event",
            json!("different-event"),
        ),
        (
            "/response/synthetic_handoff/record",
            json!("different-channel"),
        ),
        (
            "/response/synthetic_handoff/consumer",
            json!("different-consumer"),
        ),
        (
            "/response/synthetic_handoff/provider",
            json!("different-provider"),
        ),
        (
            "/response/synthetic_handoff/response",
            json!("different-receipt-response"),
        ),
        (
            "/response/synthetic_handoff/executor",
            json!("https://secret.example"),
        ),
        (
            "/response/synthetic_handoff/executor",
            json!("x".repeat(129)),
        ),
        ("/response/synthetic_handoff", Value::Null),
    ] {
        let mut conflicting = frame.clone();
        *conflicting.pointer_mut(pointer).unwrap() = invalid;
        assert!(
            verify(&conflicting).is_none(),
            "accepted conflicting {pointer}"
        );
    }
}
