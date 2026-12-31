use super::containment_test_support::{manager, Store};
use super::*;
use std::{sync::Arc, time::Duration};
use tokio::time::Instant;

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
