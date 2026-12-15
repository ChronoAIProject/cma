use super::*;
use crate::telemetry::{observability_test_support::Capture, routed_turn};
use serde_json::json;
use std::time::Instant;

fn response(status: u16, body: String, headers: &[(&str, &str)]) -> reqwest::Response {
    let mut builder = axum::http::Response::builder().status(status);
    for (key, value) in headers {
        builder = builder.header(*key, *value);
    }
    builder.body(reqwest::Body::from(body)).unwrap().into()
}
fn created() -> String {
    format!(
        "id: 0\nevent: response.created\ndata: {}\n\n",
        json!({
            "type":"response.created","sequence_number":0,"response":{
                "id":"resp_synthetic","object":"response","status":"queued",
                "conversation":{"id":"agt_synthetic"},"metadata":{},"output":[]
            }
        })
    )
}
async fn validate(capture: &Capture, response: reqwest::Response) -> FrozenSubmission {
    capture
        .run(routed_turn::observe_execution(async {
            routed_turn::activate("cma_codex", None);
            validate_response(
                &ProviderSlug::new("cma_codex").unwrap(),
                response,
                &BTreeMap::new(),
                Instant::now(),
                None,
                None,
            )
            .await
        }))
        .await
}

#[tokio::test]
async fn observability_acceptance_requires_validated_created_frame() {
    let headers = [
        ("x-cma-response-id", "resp_synthetic"),
        ("content-type", "text/event-stream"),
    ];
    let capture = Capture::new();
    assert!(
        matches!(validate(&capture, response(200, created(), &headers)).await, FrozenSubmission::Accepted(id) if id == "resp_synthetic")
    );
    assert_eq!(
        capture.sample(
            "cmaeg_provider_accept_seconds_count",
            &[("provider", "cma_codex")]
        ),
        1.
    );
    let events = capture.events("provider accepted turn");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].target, "cmaeg::turns::consume");
    assert_eq!(events[0].level, tracing::Level::INFO);
    assert_eq!(events[0].fields.len(), 3);
    assert_eq!(events[0].fields["metric"], "cmaeg_provider_accept_seconds");
    assert_eq!(
        events[0].fields["duration_seconds"].as_f64().unwrap(),
        capture.sample(
            "cmaeg_provider_accept_seconds_sum",
            &[("provider", "cma_codex")]
        )
    );
    for (body, headers) in [
        (String::new(), headers.to_vec()),
        ("id: 0\ndata: not-json\n\n".into(), headers.to_vec()),
        (
            created().replace("resp_synthetic", "resp_wrong"),
            headers.to_vec(),
        ),
        (created(), vec![("content-type", "text/event-stream")]),
        (
            created(),
            vec![
                ("x-cma-response-id", "resp_synthetic"),
                ("content-type", "application/json"),
            ],
        ),
        (
            created(),
            vec![
                ("x-cma-response-id", "resp_synthetic"),
                ("x-cma-response-id", "resp_synthetic"),
                ("content-type", "text/event-stream"),
            ],
        ),
        (
            created().replace("response.created", "response.completed"),
            headers.to_vec(),
        ),
    ] {
        let capture = Capture::new();
        assert!(matches!(
            validate(&capture, response(200, body, &headers)).await,
            FrozenSubmission::Unknown
        ));
        assert_eq!(
            capture.sample(
                "cmaeg_provider_accept_seconds_count",
                &[("provider", "cma_codex")]
            ),
            0.
        );
        assert_eq!(
            capture.sample(
                "cmaeg_provider_errors_total",
                &[("provider", "cma_codex"), ("kind", "provider_unavailable")]
            ),
            1.
        );
        assert_eq!(capture.events("provider turn start failed").len(), 1);
    }
}

#[tokio::test]
async fn observability_refusal_diagnostics_do_not_grant_retry_authority() {
    for (status, code, kind, verdict) in [
        (429, "conversation_not_ready", "provider_busy", "retry"),
        (
            503,
            "verified_sender_context_unavailable",
            "provider_unavailable",
            "retry",
        ),
        (
            410,
            "partition_agent_missing",
            "partition_agent_missing",
            "rejected",
        ),
        (
            409,
            "partition_agent_unavailable",
            "partition_agent_unavailable",
            "rejected",
        ),
        (
            403,
            "verified_sender_context_invalid",
            "provider_rejected",
            "rejected",
        ),
        (
            422,
            "verified_sender_context_unsupported",
            "provider_rejected",
            "rejected",
        ),
        (409, "binding_not_ready", "binding_not_ready", "unknown"),
        (501, "private_body_sentinel", "provider_rejected", "unknown"),
    ] {
        for admitted in [false, true] {
            let capture = Capture::new();
            let body = json!({"error":{"type": if status == 503 {"server_error"} else {"invalid_request_error"},"code":code,"param":"conversation","message":"private_body_sentinel"}}).to_string();
            let mut headers = vec![("content-type", "application/json")];
            if admitted {
                headers.push(("x-cma-response-id", "resp_synthetic"));
            }
            let result = validate(&capture, response(status, body, &headers)).await;
            match if admitted { "unknown" } else { verdict } {
                "retry" => assert!(matches!(
                    result,
                    FrozenSubmission::NotAcceptedWithCode { .. }
                )),
                "rejected" => assert!(matches!(result, FrozenSubmission::Rejected(_))),
                _ => assert!(matches!(result, FrozenSubmission::Unknown)),
            }
            let kind = if admitted && matches!(status, 429 | 503) {
                "provider_rejected"
            } else {
                kind
            };
            assert_eq!(
                capture.sample(
                    "cmaeg_provider_errors_total",
                    &[("provider", "cma_codex"), ("kind", kind)]
                ),
                1.,
                "{status} {code} admitted={admitted}"
            );
            let events = capture.events("provider turn start failed");
            assert_eq!(events.len(), 1);
            assert!(!format!("{events:?}").contains("private_body_sentinel"));
            if kind == "provider_busy" || (!admitted && status == 503) {
                assert!(!events[0].fields.contains_key("upstream_status"));
            } else {
                assert_eq!(events[0].fields["upstream_status"], status);
            }
        }
    }
}

#[tokio::test]
async fn observability_cancelled_acceptance_emits_no_sample_or_failure() {
    let capture = Capture::new();
    let stream = futures_util::stream::pending::<Result<bytes::Bytes, std::io::Error>>();
    let response = axum::http::Response::builder()
        .header("x-cma-response-id", "resp_synthetic")
        .header("content-type", "text/event-stream")
        .body(reqwest::Body::wrap_stream(stream))
        .unwrap()
        .into();
    let mut future = Box::pin(validate(&capture, response));
    assert!(futures_util::poll!(&mut future).is_pending());
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 1.);
    drop(future);
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
    assert_eq!(
        capture.sample(
            "cmaeg_turn_duration_seconds_count",
            &[("provider", "cma_codex"), ("outcome", "cancelled")]
        ),
        1.
    );
    assert!(capture.events("provider accepted turn").is_empty());
    assert!(capture.events("provider turn start failed").is_empty());
}
