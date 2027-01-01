use std::sync::Arc;
use std::task::Poll;

use cma_sandbox_adapter::native_http_observation::{track_wait, NativeHttpObservation};
use cma_sandbox_contract::receiver_settlement::ReceiverSettlementFailure;

#[tokio::test]
async fn observation_stays_with_the_active_request() {
    let outer = Arc::new(NativeHttpObservation::default());
    let inner = Arc::new(NativeHttpObservation::default());
    NativeHttpObservation::with_active(|observation| observation.record_status(400));
    assert_eq!(outer.status(), None);
    outer
        .observe(async {
            NativeHttpObservation::with_active(|observation| observation.record_status(503));
            NativeHttpObservation::with_active(NativeHttpObservation::record_request_started);
            NativeHttpObservation::record_origin(ReceiverSettlementFailure::AuthorityLost);
            assert!(!outer.connection_failed());
            inner
                .observe(async {
                    NativeHttpObservation::with_active(|observation| {
                        observation.record_status(412)
                    });
                    NativeHttpObservation::record_active_connection_failure(false, true);
                    NativeHttpObservation::record_oversized();
                    assert_eq!(inner.status(), Some(412));
                    assert!(inner.connection_failed());
                    assert!(inner.oversized());
                    assert!(!inner.request_started());
                    assert_eq!(inner.settlement_origin(), None);
                })
                .await;
            assert_eq!(outer.status(), Some(503));
            assert!(outer.request_started());
            assert_eq!(
                outer.settlement_origin(),
                Some(ReceiverSettlementFailure::AuthorityLost)
            );
            assert!(!outer.oversized());
            NativeHttpObservation::record_active_connection_failure(true, false);
            assert!(outer.connection_failed());
            NativeHttpObservation::record_oversized();
            NativeHttpObservation::with_active(NativeHttpObservation::clear);
            assert_eq!(outer.status(), None);
            assert!(!outer.request_started());
            assert!(!outer.connection_failed());
            assert!(!outer.oversized());
            assert_eq!(outer.settlement_origin(), None);
        })
        .await;
    assert_eq!(inner.status(), Some(412));
}

#[tokio::test]
async fn wait_observation_is_sticky() {
    let mut queued = false;
    assert_eq!(track_wait(std::future::ready(7), &mut queued).await, 7);
    assert!(!queued);
    let mut first = true;
    let work = std::future::poll_fn(|cx| {
        if std::mem::take(&mut first) {
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(8)
        }
    });
    assert_eq!(track_wait(work, &mut queued).await, 8);
    assert_eq!(track_wait(std::future::ready(9), &mut queued).await, 9);
    assert!(queued);
}
