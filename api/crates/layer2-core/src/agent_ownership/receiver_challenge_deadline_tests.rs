use super::*;

#[tokio::test(start_paused = true)]
async fn receiver_renewal_passes_the_outer_deadline_and_refuses_a_late_result() {
    let fixture = Fixture::new(false).await;
    fixture
        .store
        .coalesce_challenges
        .store(true, Ordering::SeqCst);
    fixture.store.pause_next.store(true, Ordering::SeqCst);
    let received_at = tokio::time::Instant::now();
    let cutoff = received_at + Duration::from_millis(100);
    let authority = fixture.cancelled.clone();
    let caller = tokio::spawn(async move {
        authority
            .renew_for_challenge_before(received_at, cutoff)
            .await
    });
    fixture.store.entered.notified().await;
    assert_eq!(
        *fixture.store.challenge_windows.lock().unwrap(),
        [(received_at, cutoff)]
    );
    tokio::time::advance(Duration::from_millis(101)).await;
    fixture.store.resume.notify_one();
    assert!(caller.await.unwrap().is_err());
    assert!(fixture.cancelled.receiver_cancelled());
}

#[tokio::test(start_paused = true)]
async fn a_retained_write_started_before_the_challenge_cannot_supply_its_lease() {
    let fixture = Fixture::with_policy(false, MaintenancePolicy::ContainFailures).await;
    fixture
        .store
        .coalesce_challenges
        .store(true, Ordering::SeqCst);
    fixture.store.pause_next.store(true, Ordering::SeqCst);
    let original = fixture.cancelled.clone();
    let operation = tokio::spawn(async move {
        original
            .renew_store_owned(tokio::time::Instant::now() + Duration::from_secs(2))
            .await
    });
    fixture.store.entered.notified().await;
    let received_at = tokio::time::Instant::now();
    let cutoff = received_at + Duration::from_secs(1);
    let challenge = fixture
        .cancelled
        .renew_for_challenge_before(received_at, cutoff);
    tokio::pin!(challenge);
    assert!(futures_util::poll!(&mut challenge).is_pending());
    assert!(fixture.store.challenge_windows.lock().unwrap().is_empty());
    fixture.store.resume.notify_one();
    assert!(operation.await.unwrap().is_ok());
    assert!(challenge.await.is_ok());
    assert_eq!(
        fixture
            .store
            .cancelled_owner_renewals
            .load(Ordering::SeqCst),
        2
    );
    assert_eq!(
        *fixture.store.challenge_windows.lock().unwrap(),
        [(received_at, cutoff)]
    );
}
