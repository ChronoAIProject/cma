use super::*;

#[tokio::test(start_paused = true)]
async fn ordered_maintenance_uses_cutoff_then_arrival_order() {
    let member = Arc::new(MemberAdmission::with_deadline_ordering(
        "member".into(),
        true,
    ));
    let soon = Instant::now() + Duration::from_secs(1);
    let later = soon + Duration::from_secs(1);
    let held = member.acquire(later, false).await.unwrap();
    let publication = member.acquire(soon, false);
    let later_cutoff = member.acquire(later, true);
    let earlier_cutoff = member.acquire(soon, true);
    let same_cutoff = member.acquire(soon, true);
    tokio::pin!(publication, later_cutoff, earlier_cutoff, same_cutoff);
    assert!(futures_util::poll!(&mut publication).is_pending());
    assert!(futures_util::poll!(&mut later_cutoff).is_pending());
    assert!(futures_util::poll!(&mut earlier_cutoff).is_pending());
    assert!(futures_util::poll!(&mut same_cutoff).is_pending());
    drop(held);
    assert!(futures_util::poll!(&mut same_cutoff).is_pending());
    assert!(futures_util::poll!(&mut later_cutoff).is_pending());
    assert!(futures_util::poll!(&mut publication).is_pending());
    drop(earlier_cutoff.await.unwrap());
    drop(same_cutoff.await.unwrap());
    drop(later_cutoff.await.unwrap());
    assert!(publication.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn batch_reserve_changes_rank_without_preempting_the_holder() {
    let member = Arc::new(MemberAdmission::with_deadline_ordering(
        "member".into(),
        true,
    ));
    let singleton_cutoff = Instant::now() + Duration::from_secs(1);
    let batch_cutoff = singleton_cutoff + Duration::from_millis(150);
    let held = member.acquire(batch_cutoff, false).await.unwrap();
    let singleton = member.acquire(singleton_cutoff, true);
    let batch = member.acquire_before(batch_cutoff, batch_cutoff, WriteClass::RenewalBatch);
    tokio::pin!(singleton, batch);
    assert!(futures_util::poll!(&mut singleton).is_pending());
    assert!(futures_util::poll!(&mut batch).is_pending());
    drop(held);
    assert!(futures_util::poll!(&mut singleton).is_pending());
    drop(batch.await.unwrap());
    assert!(singleton.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn urgent_maintenance_uses_eligibility_cutoff_and_fifo_ties() {
    let now = Instant::now();
    let mut queue = DeadlineQueue::default();
    let batch_cutoff = now + Duration::from_millis(200);
    let later_cutoff = batch_cutoff + Duration::from_millis(10);
    let batch = queue.insert(WriteClass::RenewalBatch, batch_cutoff, batch_cutoff);
    let later = queue.insert(WriteClass::Maintenance, later_cutoff, later_cutoff);
    let tied = queue.insert(WriteClass::Maintenance, batch_cutoff, batch_cutoff);
    // Heartbeat eligibility already accounts for the wire response margin.
    let heartbeat_cutoff = now + Duration::from_millis(190);
    let heartbeat = queue.insert(
        WriteClass::Maintenance,
        now + Duration::from_millis(441),
        heartbeat_cutoff,
    );
    assert_eq!(queue.next(now), Some((heartbeat, heartbeat_cutoff)));
    queue.remove(heartbeat);
    assert_eq!(queue.next(now), Some((batch, batch_cutoff)));
    queue.remove(batch);
    assert_eq!(queue.next(now), Some((tied, batch_cutoff)));
    let tied_batch = queue.insert(WriteClass::RenewalBatch, batch_cutoff, batch_cutoff);
    assert_eq!(queue.next(now), Some((tied, batch_cutoff)));
    queue.remove(tied);
    assert_eq!(queue.next(now), Some((tied_batch, batch_cutoff)));
    queue.remove(tied_batch);
    assert_eq!(queue.next(now), Some((later, later_cutoff)));
}

#[tokio::test(start_paused = true)]
async fn an_urgent_waiter_can_take_an_unpolled_batch_turn_without_a_release() {
    let member = Arc::new(MemberAdmission::with_deadline_ordering(
        "member".into(),
        true,
    ));
    let now = Instant::now();
    let batch_cutoff = now + Duration::from_secs(1);
    let heartbeat_eligibility = now + Duration::from_millis(900);
    let heartbeat_cutoff = heartbeat_eligibility + Duration::from_millis(251);
    let held = member.acquire(heartbeat_cutoff, false).await.unwrap();
    let mut batch =
        Box::pin(member.acquire_before(batch_cutoff, batch_cutoff, WriteClass::RenewalBatch));
    assert!(futures_util::poll!(&mut batch).is_pending());
    let gate = member.clone();
    let mut heartbeat = tokio::spawn(async move {
        gate.acquire_before(
            heartbeat_cutoff,
            heartbeat_eligibility,
            WriteClass::Maintenance,
        )
        .await
        .unwrap()
    });
    tokio::task::yield_now().await;
    drop(held);
    assert!(futures_util::poll!(&mut heartbeat).is_pending());
    tokio::time::advance(Duration::from_millis(651)).await;
    let permit = heartbeat.await.unwrap();
    assert!(Instant::now() < heartbeat_eligibility);
    assert!(futures_util::poll!(&mut batch).is_pending());
    drop(permit);
    assert!(batch.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn an_unpolled_selected_waiter_cannot_keep_an_expired_turn() {
    let member = Arc::new(MemberAdmission::with_deadline_ordering(
        "member".into(),
        true,
    ));
    let soon = Instant::now() + Duration::from_millis(100);
    let later = soon + Duration::from_secs(1);
    let held = member.acquire(later, false).await.unwrap();
    let mut selected = Box::pin(member.acquire(soon, true));
    assert!(futures_util::poll!(&mut selected).is_pending());
    let survivor = member.clone();
    let mut other = tokio::spawn(async move { survivor.acquire(later, true).await.unwrap() });
    tokio::task::yield_now().await;
    drop(held);
    assert!(futures_util::poll!(&mut other).is_pending());
    tokio::time::advance(Duration::from_millis(101)).await;
    let permit = other.await.unwrap();
    assert!(Instant::now() < later);
    assert!(selected.await.is_err());
    let next = member.acquire(later, true);
    tokio::pin!(next);
    assert!(futures_util::poll!(&mut next).is_pending());
    drop(permit);
    assert!(next.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn maintenance_gets_the_first_turn_and_other_members_progress() {
    let member = Arc::new(MemberAdmission::new("member-a".into()));
    let other = Arc::new(MemberAdmission::new("member-b".into()));
    let deadline = Instant::now() + Duration::from_secs(2);
    let held = member.acquire(deadline, false).await.unwrap();
    let low = member.acquire(deadline, false);
    let high = member.acquire(deadline, true);
    tokio::pin!(low, high);
    assert!(futures_util::poll!(&mut low).is_pending());
    assert!(futures_util::poll!(&mut high).is_pending());
    let _other = other.acquire(deadline, false).await.unwrap();
    drop(held);
    assert!(futures_util::poll!(&mut low).is_pending());
    let priority = high.await.unwrap();
    assert!(futures_util::poll!(&mut low).is_pending());
    drop(priority);
    assert!(low.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn dropped_and_expired_maintenance_waiters_release_priority() {
    let member = Arc::new(MemberAdmission::new("member".into()));
    let deadline = Instant::now() + Duration::from_secs(2);
    let held = member.acquire(deadline, false).await.unwrap();
    let mut cancelled = Box::pin(member.acquire(deadline, true));
    assert!(futures_util::poll!(&mut cancelled).is_pending());
    drop(cancelled);
    assert!(member
        .acquire(Instant::now() + Duration::from_millis(1), true)
        .await
        .is_err());
    drop(held);
    assert!(member.acquire(deadline, false).await.is_ok());
    assert!(member.acquire(Instant::now(), true).await.is_err());
}
