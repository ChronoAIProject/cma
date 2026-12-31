use super::containment_test_support::{manager, Store};
use super::*;
use crate::contained_drain::{drain_with_membership, DrainMembership, DrainState, DrainSupervisor};
use std::{
    cell::Cell,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::{sync::Mutex, time::Instant};

#[tokio::test(start_paused = true)]
async fn an_expiry_is_asked_for_only_after_the_drain_and_the_local_end() {
    let store = Arc::new(Store::default());
    let coordinator = manager(store.clone(), false, 1).await;
    let cutoff = || Instant::now() + Duration::from_secs(5);
    let answers = |next: Vec<Result<bool, OwnershipError>>| {
        *store.expiry.lock().unwrap() = next.into();
    };
    answers(vec![Ok(true)]);
    let stale = Err(OwnershipError::Stale);
    assert_eq!(
        coordinator.confirm_expired_membership(cutoff()).await,
        stale
    );
    assert_eq!(coordinator.quiesce_drain(cutoff()).await, stale);
    coordinator.begin_drain().await;
    coordinator.quiesce_drain(cutoff()).await.unwrap();
    assert_eq!(
        coordinator.confirm_expired_membership(cutoff()).await,
        stale
    );
    assert_eq!(store.expiry.lock().unwrap().len(), 1);

    tokio::time::advance(Duration::from_millis(MEMBER_LEASE_MS)).await;
    let begun = Instant::now();
    answers(vec![Ok(false), Ok(false), Ok(true), Ok(false)]);
    coordinator
        .confirm_expired_membership(cutoff())
        .await
        .unwrap();
    assert!(begun.elapsed() >= Duration::from_millis(100));
    assert_eq!(store.expiry.lock().unwrap().len(), 1);

    answers(vec![Ok(false), Err(OwnershipError::Stale), Ok(true)]);
    assert_eq!(
        coordinator.confirm_expired_membership(cutoff()).await,
        stale
    );
    assert_eq!(store.expiry.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_store_that_keeps_a_member_alive_ends_the_wait_at_the_cutoff() {
    let store = Arc::new(Store::default());
    let coordinator = manager(store.clone(), false, 1).await;
    coordinator.begin_drain().await;
    tokio::time::advance(Duration::from_millis(MEMBER_LEASE_MS)).await;
    *store.expiry.lock().unwrap() = vec![Ok(false); 100].into();
    let until = Instant::now() + Duration::from_millis(220);
    let end = coordinator.confirm_expired_membership(until).await;
    assert!(matches!(end, Err(OwnershipError::Unavailable(_))));
    assert!(Instant::now() >= until);
    let left = store.expiry.lock().unwrap().len();
    assert!((94..=96).contains(&left), "{left}");
    // Past the cutoff the store is not asked at all.
    let end = coordinator.confirm_expired_membership(until).await;
    assert!(matches!(end, Err(OwnershipError::Unavailable(_))));
    assert_eq!(store.expiry.lock().unwrap().len(), left);
}

#[tokio::test(start_paused = true)]
async fn contained_expiry_finishes_its_store_read_before_opening_the_episode() {
    let store = Arc::new(Store::default());
    let coordinator = manager(store.clone(), false, 1).await;
    let task = Mutex::new(None);
    let outcome = OnceLock::new();
    let episode = OnceLock::new();
    let closed = Cell::new(false);
    let lifecycle = Cell::new(false);
    let drain = |until| {
        let (closed, lifecycle, store) = (&closed, &lifecycle, &store);
        drain_with_membership(
            DrainState {
                coordinator: &coordinator,
                episode: &episode,
                supervisor: DrainSupervisor {
                    task: &task,
                    outcome: &outcome,
                },
            },
            until,
            DrainMembership::Expired,
            move || {
                assert!(store.expiry.lock().unwrap().is_empty());
                closed.set(true);
            },
            move |observed_until| {
                assert!(closed.get());
                assert_eq!(observed_until, until);
                lifecycle.set(true);
                std::future::ready(Ok(()))
            },
            |_| async { panic!("contained expiry must use the contained drain") },
            |_| panic!("this fixture has no receiver"),
        )
    };
    *store.expiry.lock().unwrap() = [Ok(true)].into();
    coordinator.stop_admission();
    let early = drain(Instant::now() + Duration::from_secs(5)).await;
    assert_eq!(
        early,
        Err(format!(
            "Agent Manager membership expiry was not confirmed: {}",
            OwnershipError::Stale
        ))
    );
    assert!(episode.get().is_none());
    assert!(!closed.get() && !lifecycle.get());
    assert_eq!(store.expiry.lock().unwrap().len(), 1);

    tokio::time::advance(Duration::from_millis(MEMBER_LEASE_MS)).await;
    drain(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    assert!(lifecycle.get());
    assert!(episode.get().unwrap().membership_withdrawn.get().is_none());
}
