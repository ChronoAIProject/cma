use super::*;
use std::time::Duration;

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

#[tokio::test(start_paused = true)]
async fn overlapping_renewals_cannot_starve_queued_normal_waiters() {
    let admission = Arc::new(MemberAdmission::new("member-a".into()));
    let deadline = Instant::now() + Duration::from_secs(2);

    // Priority operations run freely when no normal waiter is queued.
    for _ in 0..=MAX_CONSECUTIVE_PRIORITY_TURNS {
        let permit = admission.admit_member("member-a", deadline, "renew").await;
        assert!(permit.is_ok());
    }

    let held = admission
        .admit_member("member-a", deadline, "start_agent")
        .await
        .unwrap();
    let start_agent = admission.admit_member("member-a", deadline, "start_agent");
    let release = admission.admit_member("member-a", deadline, "release");
    let renew_1 = admission.admit_member("member-a", deadline, "renew");
    let renew_2 = admission.admit_member("member-a", deadline, "renew_batch");
    let renew_3 = admission.admit_member("member-a", deadline, "heartbeat");
    tokio::pin!(start_agent, release, renew_1, renew_2, renew_3);
    assert!(futures_util::poll!(&mut start_agent).is_pending());
    assert!(futures_util::poll!(&mut release).is_pending());
    assert!(futures_util::poll!(&mut renew_1).is_pending());
    assert!(futures_util::poll!(&mut renew_2).is_pending());
    assert!(futures_util::poll!(&mut renew_3).is_pending());

    drop(held);
    assert!(futures_util::poll!(&mut start_agent).is_pending());
    let p1 = renew_1.await.unwrap();
    drop(p1);
    assert!(futures_util::poll!(&mut start_agent).is_pending());
    let p2 = renew_2.await.unwrap();
    drop(p2);

    // After MAX_CONSECUTIVE_PRIORITY_TURNS, renew_3 must yield to the oldest normal waiter.
    assert!(futures_util::poll!(&mut renew_3).is_pending());
    assert!(futures_util::poll!(&mut release).is_pending());
    let first_normal = start_agent.await.unwrap();
    drop(first_normal);

    // Running a normal op resets the priority counter, so renew_3 now runs before release.
    assert!(futures_util::poll!(&mut release).is_pending());
    let p3 = renew_3.await.unwrap();
    drop(p3);
    assert!(release.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn multi_member_admission_deduplicates_and_avoids_abba_deadlock() {
    let admission = Arc::new(MemberAdmission::new("member-a".into()));
    let deadline = Instant::now() + Duration::from_secs(2);

    // Duplicate entries collapse to one permit instead of self-deadlocking.
    let dedup = admission
        .admit_members(&["member-a", "member-a"], deadline, "acquire")
        .await
        .unwrap();
    assert_eq!(dedup.len(), 1);
    drop(dedup);

    // Hold member-b while an A->B waiter acquires member-a and waits on member-b;
    // an opposite-direction B->A waiter must wait on member-a first (sorted order)
    // rather than holding member-b and deadlocking.
    let held_b = admission
        .admit_member("member-b", deadline, "acquire")
        .await
        .unwrap();
    let a_to_b = admission.admit_members(&["member-a", "member-b"], deadline, "acquire");
    let b_to_a = admission.admit_members(&["member-b", "member-a"], deadline, "acquire");
    tokio::pin!(a_to_b, b_to_a);
    assert!(futures_util::poll!(&mut a_to_b).is_pending());
    assert!(futures_util::poll!(&mut b_to_a).is_pending());
    drop(held_b);

    let first = a_to_b.await.unwrap();
    assert_eq!(first.len(), 2);
    assert!(futures_util::poll!(&mut b_to_a).is_pending());
    drop(first);

    let second = b_to_a.await.unwrap();
    assert_eq!(second.len(), 2);
}
