use super::{observability_fence::StartFence, test_support::fixture};
use crate::{
    ingress::routing_store::{AdmittedPlan, EventIdentity},
    telemetry::{
        observability_test_support::Capture,
        routed_turn as turn,
        timing::{IngressTiming, MediaLabel},
    },
};
use cmaeg_core::{activity::ActivityKind, ids::ConversationId};
use serde_json::json;
use std::time::{Duration, Instant};

fn plan() -> AdmittedPlan {
    let mut activity = fixture::message("media fixture");
    if let ActivityKind::Message { attachments, .. } = &mut activity.kind {
        attachments.push(super::builder_test_media::attachment());
    }
    let request = fixture::request(fixture::targets, activity);
    let routed = fixture::routed(&request);
    let identity = EventIdentity {
        owner: request.channel.definition.owner.subject.clone(),
        channel_id: request.channel.id.clone(),
        record_id: request.channel.pointer.record_id.clone(),
        event_id: request.activity.event_id.clone(),
    };
    serde_json::from_value(json!({
        "kind":"ordinary_route_payload_v1", "admission_id":identity.admission_id(), "identity":identity,
        "request_hash":"synthetic", "admitted_at":fixture::NOW, "retained_until":fixture::NOW+900,
        "activity":routed.activity, "source":routed.source, "source_body":"",
        "targets":routed.targets.iter().enumerate().map(|(n, launch)| json!({"id":format!("synthetic-{n}"),"launch":launch})).collect::<Vec<_>>()
    })).unwrap()
}
fn ingress(capture: &Capture, media: &str, cold: bool) -> f64 {
    capture.sample(
        "cmaeg_ingress_to_provider_seconds_count",
        &[
            ("source", "custom"),
            ("media", media),
            ("cold", if cold { "true" } else { "false" }),
        ],
    )
}

#[tokio::test]
async fn observability_fence_orders_same_conversation_and_preserves_other_conversations() {
    let capture = Capture::new();
    let plan = plan();
    let fence = StartFence::new(Duration::from_secs(30));
    let mut first = fence.enter(&plan, &plan.targets[0]);
    assert!(!first.waits());
    let timing = IngressTiming::new("custom");
    timing.received();
    let mut second = Box::pin(capture.run(turn::observe_execution(async {
        turn::activate("cma_codex", Some(timing.clone()));
        let mut second = fence.enter(&plan, &plan.targets[0]);
        assert!(second.waits());
        turn::mark_prepared();
        assert_eq!(timing.media(), MediaLabel::Fenced);
        assert!(second.wait(fence.bound).await);
        timing.written(Instant::now());
    })));
    assert!(futures_util::poll!(&mut second).is_pending());
    assert_eq!(
        capture.sample("cmaeg_media_fence_wait_seconds_count", &[]),
        0.
    );
    let mut other = plan.targets[0].clone();
    other.launch.event.conversation_id = ConversationId::new("separate-conversation").unwrap();
    assert!(!fence.enter(&plan, &other).waits());
    first.release();
    second.await;
    assert_eq!(
        capture.sample("cmaeg_media_fence_wait_seconds_count", &[]),
        1.
    );
    assert_eq!(ingress(&capture, "fenced", false), 1.);
    assert_eq!(capture.sample("cmaeg_turns_inflight", &[]), 0.);
}

#[tokio::test(start_paused = true)]
async fn observability_fence_bound_and_cancellation_have_exact_emission_rules() {
    let capture = Capture::new();
    let mut plan = plan();
    let fence = StartFence::new(Duration::from_secs(35));
    let mut first = fence.enter(&plan, &plan.targets[0]);
    let mut cancelled = fence.enter(&plan, &plan.targets[0]);
    let mut successor = fence.enter(&plan, &plan.targets[0]);
    {
        let mut waiting = Box::pin(capture.run(cancelled.wait(fence.bound)));
        assert!(futures_util::poll!(&mut waiting).is_pending());
    }
    drop(cancelled);
    assert_eq!(
        capture.sample("cmaeg_media_fence_wait_seconds_count", &[]),
        0.
    );
    {
        let mut waiting = Box::pin(capture.run(successor.wait(fence.bound)));
        assert!(futures_util::poll!(&mut waiting).is_pending());
    }
    first.release();
    assert!(capture.run(successor.wait(fence.bound)).await);
    assert_eq!(
        capture.sample("cmaeg_media_fence_wait_seconds_count", &[]),
        1.
    );
    let mut timed_out = fence.enter(&plan, &plan.targets[0]);
    assert!(!capture.run(timed_out.wait(fence.bound)).await);
    assert_eq!(
        capture.sample("cmaeg_media_fence_wait_seconds_count", &[]),
        2.
    );
    drop((first, successor, timed_out));
    if let ActivityKind::Message { attachments, .. } = &mut plan.activity.kind {
        attachments.clear();
    }
    let mut inert = fence.enter(&plan, &plan.targets[0]);
    assert!(!inert.waits());
    assert!(capture.run(inert.wait(fence.bound)).await);
    assert_eq!(
        capture.sample("cmaeg_media_fence_wait_seconds_count", &[]),
        2.
    );
}

#[tokio::test]
async fn observability_media_fanout_first_write_retry_and_recovery() {
    for first_prepared in [true, false] {
        for cold in [false, true] {
            let capture = Capture::new();
            let timing = IngressTiming::new("custom");
            timing.received();
            if cold {
                timing.triggered_restore();
            }
            capture
                .run(turn::observe_execution(async {
                    turn::activate("cma_codex", Some(timing.clone()));
                    if first_prepared {
                        turn::mark_prepared();
                    }
                    timing.written(Instant::now());
                }))
                .await;
            capture
                .run(turn::observe_execution(async {
                    turn::activate("cma_codex", Some(timing.clone()));
                    turn::mark_prepared();
                    turn::mark_fenced();
                    timing.written(Instant::now());
                }))
                .await;
            assert_eq!(
                ingress(
                    &capture,
                    if first_prepared { "prepared" } else { "none" },
                    cold
                ),
                1.
            );
            assert_eq!(ingress(&capture, "fenced", cold), 0.);
            // Recovery has no original receive Instant and cannot invent an ingress sample.
            capture
                .run(turn::observe_execution(async {
                    turn::activate("cma_codex", None);
                    turn::mark_prepared();
                    let timing = IngressTiming::new("routed");
                    turn::apply_media(&timing);
                    assert_eq!(timing.media(), MediaLabel::Prepared);
                    timing.written(Instant::now());
                }))
                .await;
            assert_eq!(
                capture.sample(
                    "cmaeg_ingress_to_provider_seconds_count",
                    &[
                        ("source", "routed"),
                        ("media", "prepared"),
                        ("cold", "false")
                    ]
                ),
                0.
            );
        }
    }
}
