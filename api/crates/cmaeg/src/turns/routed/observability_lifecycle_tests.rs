use crate::{
    providers::{ProviderError, ResponsesEvent},
    telemetry::{
        observability_test_support::Capture,
        provider_failure::{self, ProviderCall},
        routed_turn as turn,
    },
};
use futures_util::FutureExt;
use std::{
    future::pending,
    panic::AssertUnwindSafe,
    time::{Duration, Instant},
};

fn duration(capture: &Capture, outcome: &str) -> f64 {
    capture.sample(
        "cmaeg_turn_duration_seconds_count",
        &[("provider", "cma_codex"), ("outcome", outcome)],
    )
}
fn errors(capture: &Capture, kind: &str) -> f64 {
    capture.sample(
        "cmaeg_provider_errors_total",
        &[("provider", "cma_codex"), ("kind", kind)],
    )
}
#[tokio::test]
async fn observability_inflight_tracks_owned_futures_and_balances_cancel_and_unwind() {
    let capture = Capture::new();
    let work = || {
        turn::observe_execution(async {
            turn::activate("cma_codex", None);
            turn::activate("must-not-replace-provider", None);
            pending::<()>().await;
        })
    };
    let mut first = Box::pin(capture.run(work()));
    let mut second = Box::pin(capture.run(work()));
    assert!(futures_util::poll!(&mut first).is_pending());
    assert!(futures_util::poll!(&mut second).is_pending());
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 2.);
    assert_eq!(duration(&capture, "cancelled"), 0.);
    drop(first);
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 1.);
    drop(second);
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
    assert_eq!(duration(&capture, "cancelled"), 2.);
    let result = capture
        .run(
            AssertUnwindSafe(turn::observe_execution(async {
                turn::activate("cma_codex", None);
                turn::start_failure("provider_busy");
                panic!("synthetic unwind");
            }))
            .catch_unwind(),
        )
        .await;
    assert!(result.is_err());
    assert_eq!(duration(&capture, "cancelled"), 3.);
    assert_eq!(errors(&capture, "provider_busy"), 0.);
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
    capture.run(turn::observe_execution(async {})).await;
    assert_eq!(duration(&capture, "cancelled"), 3.);
}

#[tokio::test]
async fn observability_terminal_outcome_requires_durable_acknowledgement() {
    for (event, kind) in [
        (
            ResponsesEvent::Completed {
                response: serde_json::json!({}),
                matching_response_identity: true,
            },
            "completed",
        ),
        (
            ResponsesEvent::Failed {
                error: crate::providers::ResponseError {
                    code: "synthetic".into(),
                    message: "private-error".into(),
                },
            },
            "failed",
        ),
        (
            ResponsesEvent::Incomplete {
                reason: "synthetic".into(),
            },
            "incomplete",
        ),
    ] {
        for acknowledged in [false, true] {
            let capture = Capture::new();
            capture
                .run(turn::observe_execution(async {
                    turn::activate("cma_codex", None);
                    turn::terminal(&event);
                    assert_eq!(duration(&capture, kind), 0.);
                    if acknowledged {
                        turn::acknowledge_terminal();
                    }
                }))
                .await;
            assert_eq!(
                duration(&capture, if acknowledged { kind } else { "cancelled" }),
                1.
            );
            assert_eq!(
                errors(&capture, kind),
                f64::from(acknowledged && kind != "completed")
            );
        }
    }
    let capture = Capture::new();
    capture
        .run(turn::observe_execution(async {
            turn::activate("cma_codex", None);
            turn::replayed();
        }))
        .await;
    assert_eq!(duration(&capture, "replayed"), 1.);
}

#[tokio::test]
async fn observability_drop_preserves_acknowledged_terminal_outcomes() {
    for (event, kind) in [
        (
            ResponsesEvent::Completed {
                response: serde_json::json!({}),
                matching_response_identity: true,
            },
            "completed",
        ),
        (
            ResponsesEvent::Failed {
                error: crate::providers::ResponseError {
                    code: "synthetic".into(),
                    message: "synthetic".into(),
                },
            },
            "failed",
        ),
        (
            ResponsesEvent::Incomplete {
                reason: "synthetic".into(),
            },
            "incomplete",
        ),
    ] {
        for acknowledged in [false, true] {
            let capture = Capture::new();
            let mut work = Box::pin(capture.run(turn::observe_execution(async {
                turn::activate("cma_codex", None);
                turn::terminal(&event);
                if acknowledged {
                    turn::acknowledge_terminal();
                }
                pending::<()>().await;
            })));
            assert!(futures_util::poll!(&mut work).is_pending());
            assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 1.);
            drop(work);
            assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
            assert_eq!(duration(&capture, kind), f64::from(acknowledged));
            assert_eq!(duration(&capture, "cancelled"), f64::from(!acknowledged));
            assert_eq!(
                errors(&capture, kind),
                f64::from(acknowledged && kind != "completed")
            );
            if !acknowledged || kind == "completed" {
                assert!(!capture.scrape().contains("cmaeg_provider_errors_total"));
            }
        }
    }
}

#[tokio::test]
async fn observability_reconnects_commit_only_exhausted_provider_errors() {
    for succeeds in [false, true] {
        let capture = Capture::new();
        capture
            .run(turn::observe_execution(async {
                turn::activate("cma_codex", None);
                for _ in 0..3 {
                    turn::stream_failure();
                }
                if succeeds {
                    turn::reconnected();
                    turn::replayed();
                }
                turn::exhausted();
            }))
            .await;
        assert_eq!(errors(&capture, "stream_lost"), f64::from(!succeeds));
        assert_eq!(
            duration(&capture, if succeeds { "replayed" } else { "stream_lost" }),
            1.
        );
    }
    for stage in [
        "output_too_large",
        "delivery_unavailable",
        "stream_authority_changed",
    ] {
        let capture = Capture::new();
        capture
            .run(turn::observe_execution(async {
                turn::activate("cma_codex", None);
                turn::start_failure("provider_busy");
                turn::stage_failure(stage);
            }))
            .await;
        assert_eq!(errors(&capture, stage), 1.);
        assert_eq!(errors(&capture, "provider_busy"), 0.);
    }
}

#[test]
fn observability_acceptance_uses_exact_socket_clock_and_field_schema() {
    let capture = Capture::new();
    let at = Instant::now();
    capture.within(|| provider_failure::accepted("cma_codex", at, at + Duration::from_millis(125)));
    assert_eq!(
        capture.sample(
            "cmaeg_provider_accept_seconds_sum",
            &[("provider", "cma_codex")]
        ),
        0.125
    );
    let events = capture.events("provider accepted turn");
    assert_eq!(events[0].fields["duration_seconds"], 0.125);
}

#[tokio::test]
async fn observability_typed_start_failure_matrix_is_bounded_and_safe() {
    let sentinel = "private-prompt-bearer-event-reference-sentinel";
    let mut cases = vec![
        (
            ProviderError::UnknownProvider(sentinel.into()),
            "unknown_provider",
            "provider_unavailable",
            503,
        ),
        (
            ProviderError::InvalidRequest(sentinel.into()),
            "invalid_request",
            "provider_unavailable",
            503,
        ),
        (ProviderError::Capacity, "capacity", "provider_busy", 503),
        (
            ProviderError::Busy { retry_after: None },
            "busy",
            "provider_busy",
            503,
        ),
        (
            ProviderError::ConversationMissing,
            "conversation_missing",
            "provider_unavailable",
            503,
        ),
        (
            ProviderError::Unavailable(sentinel.into()),
            "unavailable",
            "provider_unavailable",
            503,
        ),
        (
            ProviderError::ResponseMalformed(sentinel.into()),
            "response_malformed",
            "provider_unavailable",
            503,
        ),
        (
            ProviderError::Sse(sentinel.into()),
            "sse",
            "provider_unavailable",
            503,
        ),
        (
            ProviderError::Rejected {
                status: 500,
                code: sentinel.into(),
            },
            "rejected",
            "provider_rejected",
            502,
        ),
    ];
    for (status, code) in [
        (410, "partition_agent_missing"),
        (409, "partition_agent_unavailable"),
        (409, "agent_command_admission_conflict"),
        (409, "agent_command_key_conflict"),
        (409, "binding_not_ready"),
        (409, "binding_resources_unavailable"),
        (403, "command_authority_required"),
        (403, "response_forbidden"),
        (404, "response_not_found"),
        (422, "model_mismatch"),
    ] {
        cases.push((
            ProviderError::Rejected {
                status,
                code: code.into(),
            },
            "rejected",
            code,
            status,
        ));
    }
    for (error, variant, kind, status) in cases {
        for (call, call_name) in [
            (ProviderCall::Responses, "responses"),
            (ProviderCall::Conversation, "conversation"),
        ] {
            let capture = Capture::new();
            capture
                .run(turn::observe_execution(async {
                    turn::activate("cma_codex", None);
                    provider_failure::start_failed("cma_codex", call, &error);
                    // A later journal failure must not erase the actual provider failure.
                    Err::<(), _>(super::ExecutionError::Unavailable)
                }))
                .await
                .unwrap_err();
            assert_eq!(errors(&capture, kind), 1.);
            assert_eq!(duration(&capture, kind), 1.);
            let events = capture.events("provider turn start failed");
            assert_eq!(events.len(), 1);
            let event = &events[0];
            assert_eq!(event.target, "cmaeg::turns::refusal");
            assert_eq!(event.level, tracing::Level::WARN);
            assert_eq!(event.fields["provider_call"], call_name);
            assert_eq!(event.fields["provider_error"], variant);
            assert_eq!(event.fields["gateway_detail"], kind);
            assert_eq!(event.fields["gateway_status"], status);
            assert_eq!(
                event.fields.len(),
                if variant == "rejected" { 8 } else { 6 }
            );
            assert!(!format!("{events:?}").contains(sentinel));
            if let ProviderError::Rejected { status, code } = &error {
                assert_eq!(event.fields["upstream_status"], *status);
                assert_eq!(
                    event.fields["upstream_code"],
                    if code == sentinel {
                        "unrecognized"
                    } else {
                        code
                    }
                );
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observability_abort_after_task_migration_finalizes_without_task_local_context() {
    let capture = std::sync::Arc::new(Capture::new());
    let worker_capture = capture.clone();
    let (ready, activated) = tokio::sync::oneshot::channel();
    let worker = tokio::spawn(async move {
        worker_capture
            .run(turn::observe_execution(async {
                turn::activate("cma_codex", None);
                tokio::task::yield_now().await;
                ready.send(()).unwrap();
                pending::<()>().await;
            }))
            .await;
    });
    activated.await.unwrap();
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 1.);
    worker.abort();
    assert!(worker.await.unwrap_err().is_cancelled());
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
    assert_eq!(duration(&capture, "cancelled"), 1.);
    capture
        .run(async {
            turn::start_failure("provider_busy");
            turn::mark_fenced();
            turn::acknowledge_terminal();
        })
        .await;
    assert_eq!(errors(&capture, "provider_busy"), 0.);
}

#[tokio::test]
async fn observability_alert_input_shapes_have_positive_cohort_observations() {
    use crate::telemetry::timing::IngressTiming;
    let capture = Capture::new();
    for cold in [false, true] {
        for media in ["none", "prepared", "fenced"] {
            for _ in 0..1000 {
                capture
                    .run(turn::observe_execution(async {
                        let timing = IngressTiming::new("custom");
                        timing.received();
                        if cold {
                            timing.triggered_restore();
                        }
                        turn::activate("cma_codex", Some(timing.clone()));
                        if media == "prepared" {
                            turn::mark_prepared();
                        }
                        if media == "fenced" {
                            turn::mark_fenced();
                        }
                        timing.written(Instant::now());
                    }))
                    .await;
            }
            assert_eq!(
                capture.sample(
                    "cmaeg_ingress_to_provider_seconds_count",
                    &[
                        ("source", "custom"),
                        ("cold", if cold { "true" } else { "false" }),
                        ("media", media)
                    ]
                ),
                1000.
            );
        }
    }
    for _ in 0..5 {
        capture
            .run(turn::observe_execution(async {
                turn::activate("cma_codex", None);
                provider_failure::start_failed(
                    "cma_codex",
                    ProviderCall::Responses,
                    &ProviderError::Capacity,
                );
            }))
            .await;
    }
    assert_eq!(errors(&capture, "provider_busy"), 5.);
    let scrape = capture.scrape();
    for expected in [
        "# TYPE cmaeg_provider_errors_total counter",
        "# TYPE cmaeg_turns_inflight gauge",
        "# TYPE cmaeg_turn_duration_seconds histogram",
        "# TYPE cmaeg_ingress_to_provider_seconds histogram",
    ] {
        assert!(scrape.contains(expected), "missing {expected}");
    }
}

#[tokio::test]
async fn observability_delivery_failures_keep_their_source_when_receipt_storage_fails() {
    use crate::delivery::intents::DeliveryOutcome;
    for outcome in [
        DeliveryOutcome::Confirmed {
            platform_message_id: None,
        },
        DeliveryOutcome::Rejected {
            reason: "synthetic".into(),
        },
        DeliveryOutcome::RateLimited { retry_after: 1 },
        DeliveryOutcome::Unknown {
            reason: "synthetic".into(),
        },
        DeliveryOutcome::Unsupported,
    ] {
        let capture = Capture::new();
        let failed = !matches!(outcome, DeliveryOutcome::Confirmed { .. });
        capture
            .run(turn::observe_execution(async {
                turn::activate("cma_codex", None);
                turn::delivery_outcome(&outcome);
                Err::<(), _>(super::ExecutionError::Unavailable)
            }))
            .await
            .unwrap_err();
        assert_eq!(errors(&capture, "delivery_unavailable"), f64::from(failed));
        assert_eq!(
            duration(
                &capture,
                if failed {
                    "delivery_unavailable"
                } else {
                    "cancelled"
                }
            ),
            1.
        );
    }
}
