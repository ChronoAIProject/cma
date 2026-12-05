//! Full journal/provider regressions; the in-process observability tests need no sockets.
use super::{
    adapter_test_server::HttpServer, executor_tests::executor, scheduler::TargetExecutor,
    test_support::*, *,
};
use crate::{
    delivery::{durable::receipt_for, intents::DeliveryOutcome},
    telemetry::{observability_test_support::Capture, routed_turn},
};
use serde_json::json;
use std::{
    sync::{atomic::Ordering, Arc},
    time::Duration,
};

fn count(capture: &Capture, family: &str, label: &str, value: &str) -> f64 {
    capture.sample(family, &[("provider", "cma_codex"), (label, value)])
}

#[tokio::test]
async fn real_executor_duration_spans_acceptance_and_terminal_acknowledgement() {
    for kind in ["completed", "failed", "incomplete"] {
        let setup = Setup::new(supported()).await;
        let http = HttpServer::start().await;
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        {
            let mut memory = http.memory.lock().unwrap();
            memory.config.replay_barrier = Some((entered.clone(), release.clone()));
            memory.config.replay_frames = Some(vec![
                json!({"type":"response.created","sequence_number":0,"response":{"id":"resp_accepted","object":"response","status":"queued","conversation":{"id":"agt_native"},"metadata":{},"output":[]}}),
                json!({"type":format!("response.{kind}"),"sequence_number":1,"response":{"id":"resp_accepted","object":"response","status":kind,"conversation":{"id":"agt_native"},"metadata":{},"output":[],"error":{"code":"synthetic","message":"private-diagnostic"},"incomplete_details":{"reason":"synthetic"}}}),
            ]);
        }
        let (runner, mut rx, work) = executor(&setup, &http);
        let capture = Capture::new();
        capture
            .run(async {
                let (result, ()) = tokio::join!(runner.execute(&work), async {
                    entered.notified().await;
                    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 1.);
                    assert_eq!(
                        capture.sample(
                            "cmaeg_provider_accept_seconds_count",
                            &[("provider", "cma_codex")]
                        ),
                        1.
                    );
                    assert_eq!(
                        count(
                            &capture,
                            "cmaeg_turn_duration_seconds_count",
                            "outcome",
                            kind
                        ),
                        0.
                    );
                    release.notify_one();
                    if kind != "completed" {
                        let command = super::delivery_tests::command(&mut rx).await;
                        command
                            .receipt
                            .send(receipt_for(DeliveryOutcome::Confirmed {
                                platform_message_id: Some("synthetic-reply".into()),
                            }))
                            .unwrap();
                    }
                });
                assert!(matches!(result, scheduler::Disposition::Settled));
            })
            .await;
        assert_eq!(
            count(
                &capture,
                "cmaeg_turn_duration_seconds_count",
                "outcome",
                kind
            ),
            1.
        );
        assert_eq!(
            count(&capture, "cmaeg_provider_errors_total", "kind", kind),
            f64::from(kind != "completed")
        );
        assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
        // A durable terminal projection is replayed without a POST or a second error.
        setup.server.change(&setup.target().id, |state| {
            state["phase"]["state"] = json!("accepted")
        });
        let before = http.seen().len();
        capture.run(runner.execute(&work)).await;
        assert_eq!(http.seen().len(), before);
        assert_eq!(
            count(
                &capture,
                "cmaeg_turn_duration_seconds_count",
                "outcome",
                "replayed"
            ),
            1.
        );
        assert_eq!(
            count(&capture, "cmaeg_provider_errors_total", "kind", kind),
            f64::from(kind != "completed")
        );
    }
}

#[tokio::test]
async fn provider_acceptance_survives_journal_write_loss_without_double_counting() {
    let setup = Setup::new(supported()).await;
    let http = HttpServer::start().await;
    let memory = setup.server.memory.clone();
    let id = setup.target().id.clone();
    http.memory.lock().unwrap().config.on_post = Some(Arc::new(move || {
        *memory.fault.lock().unwrap() = Some(crate::ingress::routing_store::test_server::Fault {
            id: id.clone(),
            store: true,
            lose_read: true,
            skip: 0,
        });
    }));
    let (runner, _rx, work) = executor(&setup, &http);
    let capture = Capture::new();
    capture.run(runner.execute(&work)).await;
    assert_eq!(
        capture.sample(
            "cmaeg_provider_accept_seconds_count",
            &[("provider", "cma_codex")]
        ),
        1.
    );
    assert_eq!(
        count(
            &capture,
            "cmaeg_provider_errors_total",
            "kind",
            "provider_unavailable"
        ),
        0.
    );
    setup.server.memory.clock.fetch_add(31, Ordering::SeqCst);
    capture.run(runner.execute(&work)).await;
    assert_eq!(
        http.seen()
            .iter()
            .filter(|request| request.method == "POST")
            .count(),
        1
    );
    assert_eq!(
        capture.sample(
            "cmaeg_provider_accept_seconds_count",
            &[("provider", "cma_codex")]
        ),
        1.
    );
}

#[tokio::test]
async fn real_executor_storage_claim_and_healthy_yield_are_not_provider_errors() {
    let setup = Setup::new(supported()).await;
    let http = HttpServer::start().await;
    let (mut runner, _rx, work) = executor(&setup, &http);
    let capture = Capture::new();
    let mut lease = setup
        .journal()
        .claim(&setup.plan, setup.target(), "busy-owner")
        .await
        .unwrap();
    capture.run(runner.execute(&work)).await;
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
    assert_eq!(
        count(
            &capture,
            "cmaeg_turn_duration_seconds_count",
            "outcome",
            "cancelled"
        ),
        0.
    );
    setup.journal().release(&mut lease).await.unwrap();
    runner.frame_limit = 1;
    capture.run(runner.execute(&work)).await;
    assert_eq!(
        count(
            &capture,
            "cmaeg_turn_duration_seconds_count",
            "outcome",
            "cancelled"
        ),
        1.
    );
    assert!(!capture.scrape().contains("cmaeg_provider_errors_total"));
}

#[tokio::test]
async fn fence_expiry_and_lease_loss_prevent_post_and_cancel_wait_observation() {
    for expired in [false, true] {
        let setup = Setup::new(supported()).await;
        let mut lease = setup
            .journal()
            .claim(&setup.plan, setup.target(), "fence-owner")
            .await
            .unwrap();
        let fence = &setup.journal().start_fence;
        let mut media_plan = setup.plan.clone();
        if let cmaeg_core::activity::ActivityKind::Message { attachments, .. } =
            &mut media_plan.activity.kind
        {
            attachments.push(super::builder_test_media::attachment());
        }
        let _first = fence.enter(&media_plan, setup.target());
        let mut second = fence.enter(&setup.plan, setup.target());
        if expired {
            lease.state.event_expires_at = fixture::NOW;
        } else {
            setup.server.change(&setup.target().id, |state| {
                state["ownership"]["claim"] = "another-owner".into()
            });
        }
        let capture = Capture::new();
        let result = capture
            .run(routed_turn::observe_execution(async {
                routed_turn::activate("cma_codex", None);
                super::observability_fence::remaining(
                    setup.journal(),
                    &mut lease,
                    second.wait(Duration::from_secs(35)),
                )
                .await
            }))
            .await;
        assert_eq!(
            result,
            Err(if expired {
                ExecutionError::Expired
            } else {
                ExecutionError::LostLease
            })
        );
        assert!(setup.port.starts.lock().unwrap().is_empty());
        assert_eq!(
            capture.sample("cmaeg_media_fence_wait_seconds_count", &[]),
            0.
        );
        assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
        assert_eq!(
            count(
                &capture,
                "cmaeg_turn_duration_seconds_count",
                "outcome",
                "cancelled"
            ),
            1.
        );
    }
}

#[tokio::test]
async fn nonreplica_fence_renews_beyond_the_original_thirty_second_lease() {
    let setup = Setup::new(supported()).await;
    let mut lease = setup
        .journal()
        .claim(&setup.plan, setup.target(), "fence-owner")
        .await
        .unwrap();
    let original_until = lease.state.ownership.until;
    let mut media_plan = setup.plan.clone();
    if let cmaeg_core::activity::ActivityKind::Message { attachments, .. } =
        &mut media_plan.activity.kind
    {
        attachments.push(super::builder_test_media::attachment());
    }
    let fence = &setup.journal().start_fence;
    let mut first = fence.enter(&media_plan, setup.target());
    let mut second = fence.enter(&setup.plan, setup.target());
    let capture = Capture::new();
    capture
        .run(async {
            let (result, ()) = tokio::join!(
                super::observability_fence::remaining(
                    setup.journal(),
                    &mut lease,
                    second.wait(Duration::from_secs(60))
                ),
                async {
                    for _ in 0..3 {
                        let now = setup.server.memory.clock.fetch_add(10, Ordering::SeqCst) + 10;
                        tokio::time::timeout(Duration::from_secs(15), async {
                            loop {
                                let (state, _) = setup
                                    .journal()
                                    .read::<TargetState>(&setup.target().id)
                                    .await
                                    .unwrap()
                                    .unwrap();
                                if state.ownership.until >= now + 30 {
                                    break;
                                }
                                tokio::task::yield_now().await;
                            }
                        })
                        .await
                        .expect("fence renews the current execution lease");
                    }
                    assert!(setup.port.starts.lock().unwrap().is_empty());
                    first.release();
                }
            );
            result.unwrap();
        })
        .await;
    assert!(lease.state.ownership.until >= original_until + 30);
    assert_eq!(
        capture.sample("cmaeg_media_fence_wait_seconds_count", &[]),
        1.
    );
}

#[tokio::test]
async fn real_dispatch_prepares_while_waiting_and_releases_ticket_before_journal_result() {
    let setup = Setup::new(supported()).await;
    let mut media_plan = setup.plan.clone();
    if let cmaeg_core::activity::ActivityKind::Message { attachments, .. } =
        &mut media_plan.activity.kind
    {
        attachments.push(super::builder_test_media::attachment());
    }
    let mut first = setup
        .journal()
        .start_fence
        .enter(&media_plan, setup.target());
    let capture = Capture::new();
    let (result, ()) = capture
        .run(async {
            tokio::join!(routed_turn::observe_execution(setup.dispatch()), async {
                tokio::time::timeout(Duration::from_secs(3), async {
                    while setup.port.prepares.load(Ordering::SeqCst) == 0 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("preparation overlaps predecessor waiting");
                assert!(setup.port.starts.lock().unwrap().is_empty());
                first.release();
            })
        })
        .await;
    assert!(matches!(result.unwrap(), DispatchOutcome::Replay { .. }));
    assert_eq!(setup.port.starts.lock().unwrap().len(), 1);
    assert_eq!(
        capture.sample("cmaeg_media_fence_wait_seconds_count", &[]),
        1.
    );
    assert!(!setup
        .journal()
        .start_fence
        .enter(&setup.plan, setup.target())
        .waits());
}
