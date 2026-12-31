use cma_sandbox_adapter::{
    relay_readiness_retry::{
        clear_marker, marker_failed, marker_invalid, marker_ready, retry_status, RelayTraceIdentity,
    },
    relay_readiness_retry_policy::{
        relay_bind_scope, relay_prepare_binding, relay_retained_text, relay_trace_outcome,
        RelayErrorKind, RelayMarkerKind, RelayTraceOutcome,
    },
};
use std::{cell::Cell, time::Duration};
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Refusal {
    Unavailable(u8),
    Rejected,
    DeadlineLost,
}

fn classify(error: &Refusal) -> RelayErrorKind {
    match error {
        Refusal::Unavailable(_) => RelayErrorKind::Unavailable,
        Refusal::Rejected => RelayErrorKind::Rejected,
        Refusal::DeadlineLost => RelayErrorKind::Other,
    }
}

fn identity() -> RelayTraceIdentity<'static> {
    RelayTraceIdentity {
        sandbox_id: "fixture",
        claim_uid: Some("claim"),
        pod_uid: "pod",
        generation: 1,
    }
}

#[tokio::test(start_paused = true)]
async fn relay_retry_preserves_original_error_and_deadlines() {
    use Refusal::{DeadlineLost, Rejected, Unavailable};
    assert_eq!(relay_bind_scope(Some(7), false), Some(7));
    assert_eq!(relay_bind_scope(Some(7), true), None);
    assert!(relay_retained_text(Some("stored"), "stored"));
    assert!(!relay_retained_text(Some("foreign"), "stored"));
    assert!(relay_prepare_binding(
        "runtime",
        "runtime",
        true,
        Some("sha"),
        "sha"
    ));
    assert!(!relay_prepare_binding(
        "runtime",
        "runtime",
        false,
        Some("sha"),
        "sha"
    ));
    assert!(!relay_prepare_binding(
        "runtime", "runtime", true, None, "sha"
    ));

    for (marker, error, expected) in [
        (
            Some(RelayMarkerKind::Unreadable),
            Some(RelayErrorKind::Rejected),
            "unreadable",
        ),
        (Some(RelayMarkerKind::Invalid), None, "invalid"),
        (
            Some(RelayMarkerKind::Ready),
            Some(RelayErrorKind::Unavailable),
            "unavailable",
        ),
        (None, Some(RelayErrorKind::Rejected), "rejected"),
        (None, Some(RelayErrorKind::Capacity), "capacity"),
        (None, Some(RelayErrorKind::Other), "unavailable"),
    ] {
        assert!(
            matches!(relay_trace_outcome(marker, error), RelayTraceOutcome::Open(label) if label == expected)
        );
    }
    assert!(matches!(
        relay_trace_outcome(Some(RelayMarkerKind::Ready), None),
        RelayTraceOutcome::MarkerReady
    ));
    assert!(matches!(
        relay_trace_outcome(None, None),
        RelayTraceOutcome::Silent
    ));

    for (limit, expected) in [
        (250, &[0][..]),
        (251, &[0, 250][..]),
        (1250, &[0, 250][..]),
        (1251, &[0, 250, 1250][..]),
        (9000, &[0, 250, 1250][..]),
    ] {
        let start = Instant::now();
        let marker_deadline = start + Duration::from_secs(9);
        let work_deadline = start + Duration::from_millis(limit);
        let mut calls = Vec::new();
        let reads = Cell::new(0);
        let result = retry_status(
            identity(),
            || {
                reads.set(reads.get() + 1);
                Ok(Some(work_deadline))
            },
            classify,
            |fresh| {
                assert_eq!(fresh, !calls.is_empty());
                calls.push(start.elapsed().as_millis());
                let error = Unavailable(calls.len() as u8);
                async move {
                    marker_failed(marker_deadline);
                    Err::<(), _>(error)
                }
            },
        )
        .await;
        assert_eq!(result, Err(Unavailable(1)));
        assert_eq!(calls, expected);
        assert_eq!(reads.get(), 3 - usize::from(limit <= 250));
    }

    let start = Instant::now();
    let mut calls = 0;
    let result = retry_status(
        identity(),
        || Ok(None),
        classify,
        |fresh| {
            calls += 1;
            async move {
                marker_failed(start + Duration::from_secs(9));
                if fresh {
                    tokio::time::sleep(Duration::from_secs(10)).await;
                }
                Err::<(), _>(Unavailable(if fresh { 2 } else { 1 }))
            }
        },
    )
    .await;
    assert_eq!(result, Err(Unavailable(1)));
    assert_eq!(calls, 2);
    assert_eq!(start.elapsed(), Duration::from_secs(3));

    for (marker, expected) in [
        (0, Err(Unavailable(1))),
        (1, Err(Rejected)),
        (2, Ok(9)),
        (3, Err(Unavailable(3))),
        (4, Err(DeadlineLost)),
    ] {
        let reads = Cell::new(0);
        let mut calls = 0;
        let outcome = retry_status(
            identity(),
            || {
                let count = reads.get() + 1;
                reads.set(count);
                if marker == 4 && count == 3 {
                    Err(DeadlineLost)
                } else {
                    Ok(None)
                }
            },
            classify,
            |fresh| {
                calls += 1;
                async move {
                    if fresh {
                        marker_ready();
                        return Ok(9);
                    }
                    match marker {
                        0 => {
                            marker_invalid();
                            Err(Unavailable(1))
                        }
                        1 => {
                            marker_failed(Instant::now() + Duration::from_secs(3));
                            Err(Rejected)
                        }
                        2 => {
                            marker_failed(Instant::now() + Duration::from_secs(3));
                            Ok(9)
                        }
                        3 => {
                            marker_failed(Instant::now() + Duration::from_secs(3));
                            clear_marker();
                            Err(Unavailable(3))
                        }
                        _ => {
                            marker_failed(Instant::now() + Duration::from_secs(3));
                            Err(Unavailable(4))
                        }
                    }
                }
            },
        )
        .await;
        assert_eq!(outcome, expected);
        assert_eq!(calls, if marker == 4 { 2 } else { 1 });
    }
}
