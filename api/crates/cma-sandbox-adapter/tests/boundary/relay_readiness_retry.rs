use cma_sandbox_adapter::{
    relay_readiness_retry::{
        clear_marker, marker_failed, marker_invalid, marker_ready, retry_status, RelayTraceIdentity,
    },
    relay_readiness_retry_policy::{
        relay_bind_scope, relay_prepare_binding, relay_retained_text, relay_trace_outcome,
        RelayErrorKind, RelayMarkerKind, RelayTraceOutcome,
    },
};
use std::{
    cell::{Cell, RefCell},
    future::{poll_fn, Future},
    pin::{pin, Pin},
    task::Poll,
    time::Duration,
};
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
        assert_eq!(reads.get(), 3 - usize::from(limit <= 250) + calls.len() - 1);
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
                if marker == 4 && count == 4 {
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

async fn poll_pending<F: Future>(mut status: Pin<&mut F>) {
    poll_fn(|cx| {
        assert!(status.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn relay_retry_rechecks_actual_time_after_each_sleep() {
    for (deadline_ms, wake_ms, first_retry_already_failed, allowed) in [
        (300, 250, false, true),
        (300, 300, false, false),
        (300, 301, false, false),
        (1300, 1250, true, true),
        (1300, 1300, true, false),
        (1300, 1301, true, false),
    ] {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(deadline_ms);
        let opens = RefCell::new(Vec::new());
        let mut status = pin!(retry_status(
            identity(),
            || Ok(None),
            classify,
            |fresh| {
                let mut opens = opens.borrow_mut();
                opens.push(start.elapsed().as_millis());
                let attempt = opens.len();
                async move {
                    if fresh && (!first_retry_already_failed || attempt == 3) {
                        Ok(9)
                    } else {
                        marker_failed(deadline);
                        Err(Refusal::Unavailable(attempt as u8))
                    }
                }
            },
        ));
        poll_pending(status.as_mut()).await;
        if first_retry_already_failed {
            tokio::time::advance(Duration::from_millis(250)).await;
            poll_pending(status.as_mut()).await;
        }
        tokio::time::advance(Duration::from_millis(
            wake_ms - if first_retry_already_failed { 250 } else { 0 },
        ))
        .await;
        let mut expected = if first_retry_already_failed {
            vec![0, 250]
        } else {
            vec![0]
        };
        if allowed {
            expected.push(u128::from(wake_ms));
        }
        assert_eq!(
            status.await,
            if allowed {
                Ok(9)
            } else {
                Err(Refusal::Unavailable(1))
            },
            "deadline {deadline_ms}, actual wake {wake_ms}"
        );
        assert_eq!(*opens.borrow(), expected);
    }
}

#[tokio::test(start_paused = true)]
async fn relay_retry_uses_fresh_work_and_keeps_the_earliest_cutoff() {
    for (first_retry_already_failed, callback_refused) in
        [(false, false), (false, true), (true, false), (true, true)]
    {
        let start = Instant::now();
        let opens = Cell::new(0);
        let work = Cell::new(Ok(None));
        let mut status = pin!(retry_status(
            identity(),
            || work.get(),
            classify,
            |fresh| {
                opens.set(opens.get() + 1);
                async move {
                    marker_failed(start + Duration::from_secs(3));
                    Err::<(), _>(Refusal::Unavailable(if fresh { 2 } else { 1 }))
                }
            }
        ));
        poll_pending(status.as_mut()).await;
        if first_retry_already_failed {
            tokio::time::advance(Duration::from_millis(250)).await;
            poll_pending(status.as_mut()).await;
        }
        let delay = Duration::from_millis(if first_retry_already_failed {
            1000
        } else {
            250
        });
        let wake = Instant::now() + delay;
        work.set(if callback_refused {
            Err(Refusal::DeadlineLost)
        } else {
            Ok(Some(wake))
        });
        tokio::time::advance(delay).await;
        let error = if callback_refused {
            Refusal::DeadlineLost
        } else {
            Refusal::Unavailable(1)
        };
        assert_eq!(status.await, Err(error));
        assert_eq!(opens.get(), 1 + usize::from(first_retry_already_failed));
    }

    let start = Instant::now();
    let opens = Cell::new(0);
    let work = Cell::new(Some(start + Duration::from_millis(1300)));
    let mut status = pin!(retry_status(
        identity(),
        || Ok(work.get()),
        classify,
        |fresh| {
            opens.set(opens.get() + 1);
            async move {
                marker_failed(start + Duration::from_secs(3));
                Err::<(), _>(Refusal::Unavailable(if fresh { 2 } else { 1 }))
            }
        }
    ));
    poll_pending(status.as_mut()).await;
    work.set(None);
    tokio::time::advance(Duration::from_millis(250)).await;
    poll_pending(status.as_mut()).await;
    tokio::time::advance(Duration::from_millis(1050)).await;
    assert_eq!(status.await, Err(Refusal::Unavailable(1)));
    assert_eq!(opens.get(), 2);
}

#[tokio::test(start_paused = true)]
async fn relay_retry_bounds_the_open_by_the_refreshed_work_cutoff() {
    let start = Instant::now();
    let deadline = start + Duration::from_millis(275);
    let work = Cell::new(None);
    let opens = Cell::new(0);
    let mut status = pin!(retry_status(
        identity(),
        || Ok(work.get()),
        classify,
        |fresh| {
            opens.set(opens.get() + 1);
            async move {
                if fresh {
                    std::future::pending().await
                } else {
                    marker_failed(start + Duration::from_secs(3));
                    Err::<(), _>(Refusal::Unavailable(1))
                }
            }
        }
    ));
    poll_pending(status.as_mut()).await;
    work.set(Some(deadline));
    tokio::time::advance(Duration::from_millis(250)).await;
    assert_eq!(status.await, Err(Refusal::Unavailable(1)));
    assert_eq!(opens.get(), 2);
    assert_eq!(Instant::now(), deadline);
}
