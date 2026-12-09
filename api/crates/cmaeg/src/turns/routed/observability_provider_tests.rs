use crate::{
    providers::{FrozenSubmission, FrozenSubmissionTelemetry, ProviderClient, ProviderRegistry},
    telemetry::observability_test_support::Capture,
};
use cmaeg_core::{
    channel::Secret,
    ids::{IdempotencyKey, ProviderSlug},
};
use std::{collections::BTreeMap, time::Duration};

#[tokio::test]
async fn observability_frozen_preflight_retains_safe_failure_diagnostics() {
    let capture = Capture::new();
    let registry = ProviderRegistry::parse(r#"[{"slug":"cma_codex","base_url":"http://127.0.0.1:1","kind":"responses_http","max_inflight":1,"paths":{"agent_card":"/card","binding":"/bindings/{binding_id}","conversation":"/bindings/{binding_id}/conversations/{conversation_id}","responses":"/responses"}}]"#).unwrap();
    let client =
        ProviderClient::new(registry, Duration::from_secs(1), Duration::from_secs(1), 1).unwrap();
    let result = capture
        .run(client.submit_frozen(
            &ProviderSlug::new("cma_codex").unwrap(),
            vec![],
            &IdempotencyKey::new("synthetic-key").unwrap(),
            &BTreeMap::new(),
            &Secret::new("synthetic-credential"),
            FrozenSubmissionTelemetry {
                nyxid_trace: false,
                timing: None,
                on_submit: Some(Box::new(|| panic!("preflight must not submit"))),
            },
        ))
        .await;
    assert!(
        matches!(result, FrozenSubmission::Rejected(code) if code == "provider_recovery_required")
    );
    let events = capture.events("provider turn start failed");
    assert_eq!(
        events.len(),
        1,
        "completed failed start must emit the legacy warning"
    );
    let event = &events[0];
    assert_eq!(event.target, "cmaeg::turns::refusal");
    assert_eq!(event.level, tracing::Level::WARN);
    assert_eq!(event.fields["provider"], "cma_codex");
    assert_eq!(event.fields["provider_call"], "responses");
    assert_eq!(event.fields["gateway_detail"], "provider_unavailable");
    assert_eq!(event.fields["gateway_status"], 503);
    assert_eq!(event.fields["provider_error"], "invalid_request");
    assert!(!event.fields.contains_key("upstream_status"));
    assert!(!event.fields.contains_key("upstream_code"));
    assert_eq!(
        capture.sample(
            "cmaeg_provider_accept_seconds_count",
            &[("provider", "cma_codex")]
        ),
        0.
    );
}

#[test]
fn observability_missing_consumer_emits_only_the_legacy_safe_event() {
    use super::{dispatcher_authority::validate_current, test_support::fixture};
    use crate::ingress::routing_store::{AdmittedPlan, EventIdentity};
    use serde_json::json;
    let request = fixture::request(
        fixture::targets,
        fixture::message("private-prompt-sentinel"),
    );
    let routed = fixture::routed(&request);
    let identity = EventIdentity {
        owner: request.channel.definition.owner.subject.clone(),
        channel_id: request.channel.id.clone(),
        record_id: request.channel.pointer.record_id.clone(),
        event_id: request.activity.event_id.clone(),
    };
    let plan: AdmittedPlan = serde_json::from_value(json!({
        "kind":"ordinary_route_payload_v1", "admission_id":identity.admission_id(), "identity":identity,
        "request_hash":"synthetic", "admitted_at":fixture::NOW, "retained_until":fixture::NOW+900,
        "activity":routed.activity, "source":routed.source, "source_body":"",
        "targets":routed.targets.iter().enumerate().map(|(n, launch)| json!({"id":format!("synthetic-{n}"),"launch":launch})).collect::<Vec<_>>()
    })).unwrap();
    let target = plan
        .targets
        .iter()
        .find(|t| !t.launch.consumer.is_default())
        .unwrap();
    let mut current = (*request.channel).clone();
    let capture = Capture::new();
    let mut changed = current.clone();
    changed.id = "cmaeg1.ch.other-synthetic".parse().unwrap();
    assert!(capture
        .within(|| validate_current(&changed, &plan, target))
        .is_err());
    assert!(capture
        .events("turn names a consumer its channel does not configure")
        .is_empty());
    // Remove the named consumer after admission, preserving the committed target.
    current
        .definition
        .routing
        .as_mut()
        .unwrap()
        .consumers
        .retain(|consumer| consumer.id != target.launch.consumer);
    assert!(capture
        .within(|| validate_current(&current, &plan, target))
        .is_err());
    let events = capture.events("turn names a consumer its channel does not configure");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].target, "cmaeg::turns::runner");
    assert_eq!(events[0].level, tracing::Level::ERROR);
    assert_eq!(events[0].fields.len(), 3);
    assert_eq!(
        events[0].fields["consumer"],
        target.launch.consumer.as_str()
    );
    assert_eq!(
        events[0].fields["error"],
        crate::providers::ProviderError::InvalidRequest("consumer is not configured".into())
            .to_string()
    );
    assert!(!format!("{:?}", events).contains("private-prompt-sentinel"));
}

#[tokio::test]
async fn observability_acceptance_timeout_keeps_legacy_warning_and_turn_timeout_metric() {
    use crate::telemetry::{provider_failure, routed_turn};
    let capture = Capture::new();
    capture
        .run(routed_turn::observe_execution(async {
            routed_turn::activate("cma_codex", None);
            provider_failure::start_timeout("cma_codex");
        }))
        .await;
    let events = capture.events("provider turn start failed");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].fields["gateway_detail"], "provider_unavailable");
    assert_eq!(events[0].fields["provider_error"], "unavailable");
    assert_eq!(events[0].fields["gateway_status"], 503);
    assert!(!events[0].fields.contains_key("upstream_status"));
    assert_eq!(
        capture.sample(
            "cmaeg_provider_errors_total",
            &[("provider", "cma_codex"), ("kind", "turn_timeout")]
        ),
        1.
    );
    assert_eq!(
        capture.sample(
            "cmaeg_turn_duration_seconds_count",
            &[("provider", "cma_codex"), ("outcome", "turn_timeout")]
        ),
        1.
    );
    assert_eq!(
        capture.sample(
            "cmaeg_provider_errors_total",
            &[("provider", "cma_codex"), ("kind", "provider_unavailable")]
        ),
        0.
    );
}

mod classifier_contract {
    use crate::providers::ProviderError;
    use crate::telemetry::provider_failure::{classify_start_failure, ProviderCall};
    use cmaeg_core::problem::ProblemCode;
    use std::sync::{Arc, Mutex};

    #[test]
    fn upstream_schema_matches_the_safe_producer_contract() {
        use cmaeg_core::problem::UpstreamRefusal;
        use utoipa::PartialSchema;
        let schema = serde_json::to_value(UpstreamRefusal::schema()).unwrap();
        let properties = &schema["properties"];
        assert_eq!(
            properties["operation"]["enum"],
            serde_json::json!(["responses", "conversation"])
        );
        assert_eq!(properties["status"]["minimum"], 100);
        assert_eq!(properties["status"]["maximum"], 599);
        let codes = properties["code"]["enum"].as_array().unwrap();
        assert_eq!(codes.len(), 12);
        for code in codes {
            let code = code.as_str().unwrap();
            let failure = classify_start_failure(
                "nyxbot",
                ProviderCall::Responses.failed(ProviderError::Rejected {
                    status: 403,
                    code: code.into(),
                }),
            );
            assert_eq!(failure.upstream.unwrap().code, code);
        }
    }

    #[derive(Clone, Default)]
    struct Logs(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for Logs {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn logged(error: ProviderError) -> String {
        let logs = Logs::default();
        let writer = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .without_time()
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            classify_start_failure("nyxbot", ProviderCall::Responses.failed(error));
        });
        let result = String::from_utf8(logs.0.lock().unwrap().clone()).unwrap();
        assert_eq!(result.lines().count(), 1);
        assert!(result.contains("WARN"));
        result
    }

    #[test]
    fn rejected_codes_are_logged_only_from_the_closed_vocabulary() {
        for code in [
            "media_source_refused",
            "partition_agent_missing",
            "partition_agent_unavailable",
            "agent_command_admission_conflict",
            "agent_command_key_conflict",
            "binding_not_ready",
            "binding_resources_unavailable",
            "command_authority_required",
            "response_forbidden",
            "response_not_found",
            "model_mismatch",
        ] {
            let line = logged(ProviderError::Rejected {
                status: 403,
                code: code.into(),
            });
            assert!(
                line.contains(&format!("upstream_code=\"{code}\"")),
                "{line}"
            );
            assert!(line.contains("upstream_status=403"), "{line}");
        }
    }

    #[test]
    fn unknown_codes_are_redacted_from_logs_and_public_metadata() {
        for code in [
            "a",
            "0",
            "_-.",
            "quota.limit-guest-42_denied",
            "private-account-identifier_42",
            "media_source_refused.private-value",
            &"a".repeat(64),
            "",
            &"a".repeat(65),
            "DENIED",
            "denied guest",
            "denied\tguest",
            "denied\r\nWARN forged",
            "denied\0",
            "denied\u{7f}",
            "é",
            "拒绝",
            "denied\" provider=\"forged",
            "<script>alert(1)</script>",
            "denied\\nforged",
        ] {
            let line = logged(ProviderError::Rejected {
                status: 403,
                code: code.into(),
            });
            assert!(line.contains("upstream_code=\"unrecognized\""), "{line}");
            assert!(
                line.contains("gateway_detail=\"provider_rejected\""),
                "{line}"
            );
            assert!(line.contains("gateway_status=502"), "{line}");
            for forbidden in ["forged", "denied", "script"] {
                assert!(!line.contains(forbidden), "{line}");
            }
            let refusal = classify_start_failure(
                "nyxbot",
                ProviderCall::Responses.failed(ProviderError::Rejected {
                    status: 403,
                    code: code.into(),
                }),
            );
            let body =
                cmaeg_core::problem::Problem::new(refusal.code, refusal.status, refusal.detail)
                    .with_upstream(refusal.upstream.unwrap());
            let json = serde_json::to_value(body).unwrap();
            assert_eq!(json["code"], "provider_rejected");
            assert_eq!(json["status"], 502);
            assert_eq!(
                json["upstream"],
                serde_json::json!({
                    "operation": "responses", "status": 403, "code": "unrecognized"
                })
            );
            assert!(!line.contains("private-account-identifier_42"));
            assert!(!line.contains("media_source_refused.private-value"));
        }
    }

    #[test]
    fn other_errors_log_only_static_variant_labels() {
        for (error, label) in [
            (
                ProviderError::UnknownProvider("private diagnostic".into()),
                "unknown_provider",
            ),
            (
                ProviderError::InvalidRequest("private diagnostic".into()),
                "invalid_request",
            ),
            (
                ProviderError::Busy {
                    retry_after: Some(std::time::Duration::from_secs(12345)),
                },
                "busy",
            ),
            (ProviderError::Capacity, "capacity"),
            (ProviderError::ConversationMissing, "conversation_missing"),
            (
                ProviderError::Unavailable("private diagnostic".into()),
                "unavailable",
            ),
            (
                ProviderError::ResponseMalformed("private diagnostic".into()),
                "response_malformed",
            ),
            (ProviderError::Sse("private diagnostic".into()), "sse"),
        ] {
            let line = logged(error);
            assert!(
                line.contains(&format!("provider_error=\"{label}\"")),
                "{line}"
            );
            for forbidden in ["private", "diagnostic", "12345", "retry_after", "upstream_"] {
                assert!(!line.contains(forbidden), "{line}");
            }
        }
    }

    #[test]
    fn rejected_provider_detail_is_carried_as_a_bounded_relay_contract() {
        let refusal = classify_start_failure(
            "nyxbot",
            ProviderCall::Responses.failed(ProviderError::Rejected {
                status: 403,
                code: "media_source_refused".into(),
            }),
        );
        assert_eq!(refusal.code, ProblemCode::ProviderRejected);
        let upstream = refusal.upstream.expect("provider detail");
        assert_eq!(upstream.operation, "responses");
        assert_eq!(upstream.status, 403);
        assert_eq!(upstream.code, "media_source_refused");
        let body = cmaeg_core::problem::Problem::new(refusal.code, refusal.status, refusal.detail)
            .with_upstream(upstream);
        let json = serde_json::to_value(body).unwrap();
        assert_eq!(json["code"], "provider_rejected");
        assert_eq!(json["upstream"]["operation"], "responses");
        assert_eq!(json["upstream"]["status"], 403);
        assert_eq!(json["upstream"]["code"], "media_source_refused");
    }

    #[test]
    fn malformed_provider_code_is_normalized_before_relay_serialization() {
        let refusal = classify_start_failure(
            "nyxbot",
            ProviderCall::Conversation.failed(ProviderError::Rejected {
                status: 403,
                code: "secret detail with spaces".into(),
            }),
        );
        let upstream = refusal.upstream.expect("provider detail");
        assert_eq!(upstream.operation, "conversation");
        assert_eq!(upstream.code, "unrecognized");
        assert!(!serde_json::to_string(&upstream)
            .unwrap()
            .contains("secret detail"));
    }
}
