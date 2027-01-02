use std::{
    cell::Cell,
    future::{poll_fn, ready, Future},
    task::Poll,
    time::Duration,
};

use cma_pools::{
    cold_activation::await_cold_activation,
    cold_activation_policy::{cold_activation_complete, ColdProviderObservation},
    warm_pool::WarmPoolStatus,
};
use tokio::{sync::Notify, time::Instant};

#[test]
fn cold_activation_requires_both_provider_and_active_status() {
    let usable = Some(ColdProviderObservation {
        observed: true,
        deleting: false,
    });
    let pending = Some(ColdProviderObservation {
        observed: false,
        deleting: false,
    });
    let deleting = Some(ColdProviderObservation {
        observed: true,
        deleting: true,
    });
    let active = Some(WarmPoolStatus::Active);
    assert!(cold_activation_complete(usable, active));
    assert!(!cold_activation_complete(pending, active));
    assert!(!cold_activation_complete(deleting, active));
    assert!(!cold_activation_complete(None, active));
    assert!(!cold_activation_complete(usable, None));
    assert!(!cold_activation_complete(usable, Some(WarmPoolStatus::Preparing)));
}

#[tokio::test]
async fn cold_activation_reads_only_after_a_usable_observation() {
    let deadline = Instant::now();
    for (observation, reads, status, expected) in [
        (None, 0, Some(WarmPoolStatus::Active), false),
        (
            Some(ColdProviderObservation { observed: false, deleting: false }),
            0,
            Some(WarmPoolStatus::Active),
            false,
        ),
        (
            Some(ColdProviderObservation { observed: true, deleting: true }),
            0,
            Some(WarmPoolStatus::Active),
            false,
        ),
        (
            Some(ColdProviderObservation { observed: true, deleting: false }),
            1,
            Some(WarmPoolStatus::Preparing),
            false,
        ),
        (
            Some(ColdProviderObservation { observed: true, deleting: false }),
            1,
            None,
            false,
        ),
        (
            Some(ColdProviderObservation { observed: true, deleting: false }),
            1,
            Some(WarmPoolStatus::Active),
            true,
        ),
    ] {
        let count = Cell::new(0);
        let result = await_cold_activation(
            None,
            deadline,
            || observation,
            || {
                count.set(count.get() + 1);
                ready(Ok::<_, &str>(status))
            },
        )
        .await
        .unwrap();
        assert_eq!(result, expected);
        assert_eq!(count.get(), reads);
    }
    assert_eq!(
        await_cold_activation(
            None,
            deadline,
            || Some(ColdProviderObservation { observed: true, deleting: false }),
            || ready(Err("storage unavailable")),
        )
        .await,
        Err("storage unavailable")
    );
}

#[tokio::test]
async fn cold_activation_retains_the_wake_registered_before_observing() {
    let change = Notify::new();
    let observations = Cell::new(0);
    let reads = Cell::new(0);
    let started = Instant::now();
    let mut wait = std::pin::pin!(await_cold_activation(
        Some(&change),
        started + Duration::from_secs(5),
        || {
            let count = observations.get();
            observations.set(count + 1);
            if count == 0 {
                change.notify_waiters();
                None
            } else {
                Some(ColdProviderObservation { observed: true, deleting: false })
            }
        },
        || {
            reads.set(reads.get() + 1);
            ready(Ok::<_, &str>(Some(WarmPoolStatus::Active)))
        },
    ));
    let result = poll_fn(|context| Poll::Ready(wait.as_mut().poll(context))).await;
    assert_eq!(result, Poll::Ready(Ok(true)));
    assert_eq!(observations.get(), 2);
    assert_eq!(reads.get(), 1);
}
