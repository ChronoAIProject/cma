use super::super::member_turns::MAX_CONSECUTIVE_PRIORITY_TURNS;
use super::*;
use std::time::Duration;

#[tokio::test(start_paused = true)]
async fn each_member_permit_handoff_wakes_only_the_next_live_writer() {
    use std::{
        future::Future,
        sync::atomic::{AtomicUsize, Ordering},
        task::{Context, Wake, Waker},
    };
    #[derive(Default)]
    struct Counter(AtomicUsize);
    impl Wake for Counter {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
    let gate = MemberAdmission::new("member".into());
    let until = store_deadline();
    let held = gate
        .admit_member("member", until, "agent_checkpoint")
        .await
        .unwrap();
    let operations = [
        "agent_conversation",
        "command_cancel",
        "agent_interrupt",
        "sandbox_lifecycle",
        "lost_revive",
        "renew_batch",
    ];
    let mut waiting = Vec::new();
    let wakes = operations.map(|_| Arc::<Counter>::default());
    for (operation, counter) in operations.into_iter().zip(&wakes) {
        let mut writer = Box::pin(gate.admit_member("member", until, operation));
        let waker = Waker::from(counter.clone());
        assert!(writer
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending());
        waiting.push(Some(writer));
    }
    drop(held);
    for index in [5, 2, 0, 1, 3, 4] {
        for (i, wake) in wakes.iter().enumerate() {
            assert_eq!(
                wake.0.swap(0, Ordering::Relaxed),
                usize::from(i == index),
                "expected {}, checking {}",
                operations[index],
                operations[i]
            );
        }
        let writer = waiting[index].take().unwrap();
        if operations[index] == "agent_interrupt" {
            // Cancel the selected ticket before it can claim its turn.
            drop(writer);
            continue;
        }
        let permit = writer.await.unwrap();
        assert!(wakes.iter().all(|w| w.0.load(Ordering::Relaxed) == 0));
        drop(permit);
    }
    assert!(wakes.iter().all(|w| w.0.load(Ordering::Relaxed) == 0));
}

impl MemberAdmission {
    async fn acquire(
        &self,
        deadline: Instant,
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        self.acquire_for(&self.member, deadline, maintenance).await
    }

    async fn acquire_for(
        &self,
        member: &str,
        deadline: Instant,
        maintenance: bool,
    ) -> Result<MemberPermit, tokio::time::error::Elapsed> {
        self.lane(member)
            .acquire(
                member,
                deadline,
                maintenance.then_some(Priority::Maintenance),
            )
            .await
    }
}

#[tokio::test(start_paused = true)]
async fn claimed_interrupt_cannot_expire_behind_a_burst_of_ordinary_writes() {
    let gate = MemberAdmission::new("member".into());
    let deadline = store_deadline();
    let held = gate
        .admit_member("member", deadline, "agent_checkpoint")
        .await
        .unwrap();
    let mut ordinary = Vec::new();
    for _ in 0..100 {
        let mut waiter = Box::pin(gate.admit_member("member", deadline, "agent_conversation"));
        assert!(futures_util::poll!(&mut waiter).is_pending());
        ordinary.push(waiter);
    }
    let mut stop = Box::pin(gate.admit_member("member", deadline, "agent_interrupt"));
    assert!(futures_util::poll!(&mut stop).is_pending());
    drop(held);
    let started = Instant::now();
    for mut waiter in ordinary {
        if let std::task::Poll::Ready(result) = futures_util::poll!(&mut stop) {
            drop(result.unwrap());
            assert_eq!(started.elapsed(), Duration::ZERO);
            assert!(waiter.await.is_ok());
            return;
        }
        let permit = waiter.as_mut().await.unwrap();
        tokio::time::advance(Duration::from_millis(20)).await;
        drop(permit);
    }
    assert!(
        stop.await.is_ok(),
        "interrupt expired behind ordinary writes"
    );
}

#[tokio::test(start_paused = true)]
async fn interrupt_bursts_respect_renewals_and_normal_writer_fairness() {
    let gate = MemberAdmission::new("member".into());
    let deadline = store_deadline();
    let held = gate
        .admit_member("member", deadline, "agent_checkpoint")
        .await
        .unwrap();
    let normal = gate.admit_member("member", deadline, "agent_conversation");
    let first = gate.admit_member("member", deadline, "agent_interrupt");
    let later = gate.admit_member("member", deadline, "agent_interrupt");
    tokio::pin!(normal, first, later);
    assert!(futures_util::poll!(&mut normal).is_pending());
    assert!(futures_util::poll!(&mut first).is_pending());
    assert!(futures_util::poll!(&mut later).is_pending());
    tokio::time::advance(Duration::from_millis(5)).await;
    let renewal = gate.admit_member("member", store_deadline(), "renew_batch");
    tokio::pin!(renewal);
    assert!(futures_util::poll!(&mut renewal).is_pending());
    drop(held);
    assert!(futures_util::poll!(&mut first).is_pending());
    drop(renewal.await.unwrap());
    assert!(futures_util::poll!(&mut normal).is_pending());
    drop(first.await.unwrap());
    assert!(futures_util::poll!(&mut later).is_pending());
    drop(normal.await.unwrap());
    assert!(later.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn renewal_burst_cannot_consume_both_priority_turns_ahead_of_a_stop() {
    let gate = MemberAdmission::new("member".into());
    let deadline = store_deadline();
    let held = gate.acquire(deadline, false).await.unwrap();
    let stop = gate.admit_member("member", deadline, "agent_interrupt");
    let normal = gate.admit_member("member", deadline, "agent_checkpoint");
    tokio::pin!(stop, normal);
    assert!(futures_util::poll!(&mut stop).is_pending());
    assert!(futures_util::poll!(&mut normal).is_pending());
    let mut renewals = Vec::new();
    for _ in 0..100 {
        let mut renewal = Box::pin(gate.admit_member("member", deadline, "renew"));
        assert!(futures_util::poll!(&mut renewal).is_pending());
        renewals.push(renewal);
    }
    drop(held);
    drop(renewals.remove(0).await.unwrap());
    assert!(matches!(
        futures_util::poll!(&mut stop),
        std::task::Poll::Ready(Ok(_))
    ));
    assert!(matches!(
        futures_util::poll!(&mut normal),
        std::task::Poll::Ready(Ok(_))
    ));
    assert!(renewals.remove(0).await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn cancelled_and_expired_interrupts_do_not_block_the_next_writer() {
    let gate = MemberAdmission::new("member".into());
    let deadline = store_deadline();
    let held = gate
        .admit_member("member", deadline, "agent_checkpoint")
        .await
        .unwrap();
    let normal = gate.admit_member("member", deadline, "agent_conversation");
    let expired = gate.admit_member(
        "member",
        Instant::now() + Duration::from_millis(1),
        "agent_interrupt",
    );
    let mut cancelled = Box::pin(gate.admit_member("member", deadline, "agent_interrupt"));
    tokio::pin!(normal, expired);
    assert!(futures_util::poll!(&mut normal).is_pending());
    assert!(futures_util::poll!(&mut expired).is_pending());
    assert!(futures_util::poll!(&mut cancelled).is_pending());
    tokio::time::advance(Duration::from_millis(1)).await;
    drop(held);
    assert!(futures_util::poll!(&mut normal).is_pending());
    drop(cancelled);
    assert!(normal.await.is_ok());
    assert!(expired.await.is_err());
}

#[tokio::test(start_paused = true)]
async fn local_heartbeat_progresses_behind_a_busy_member_but_not_an_unsettled_heartbeat() {
    let gate = MemberAdmission::new("member".into());
    let now = Instant::now();
    let deadline = now + Duration::from_secs(2);
    let busy = gate
        .admit_member("member", deadline, "publish_connection")
        .await
        .unwrap();
    let first = gate
        .admit_member("member", deadline, "heartbeat")
        .await
        .unwrap();
    assert_eq!(Instant::now(), now);
    let next = gate.admit_member("member", deadline, "heartbeat");
    let normal = gate.admit_member("member", deadline, "release");
    tokio::pin!(next, normal);
    assert!(futures_util::poll!(&mut next).is_pending());
    assert!(futures_util::poll!(&mut normal).is_pending());
    drop(first);
    drop(next.await.unwrap());
    assert!(futures_util::poll!(&mut normal).is_pending());
    drop(busy);
    assert!(normal.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn uncontested_renewals_do_not_consume_the_next_drain_turn() {
    let admission = MemberAdmission::new("member".into());
    let deadline = Instant::now() + Duration::from_secs(2);
    drop(
        admission
            .admit_member("member", deadline, "renew_batch")
            .await
            .unwrap(),
    );
    let held = admission
        .admit_member("member", deadline, "renew_lifecycle")
        .await
        .unwrap();
    let normal = admission.admit_member("member", deadline, "start_agent");
    let drain = admission.admit_member(
        "member",
        Instant::now() + Duration::from_millis(500),
        "drain",
    );
    tokio::pin!(normal, drain);
    assert!(futures_util::poll!(&mut normal).is_pending());
    assert!(futures_util::poll!(&mut drain).is_pending());
    drop(held);
    assert!(futures_util::poll!(&mut normal).is_pending());
    drop(drain.await.unwrap());
    assert!(normal.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn overdue_drain_cannot_block_a_live_renewal_before_its_timeout_is_polled() {
    let gate = MemberAdmission::new("member".into());
    let now = Instant::now();
    let deadline = now + Duration::from_secs(2);
    let held = gate.acquire_for("member", deadline, false).await.unwrap();
    let drain = gate.admit_member("member", now + Duration::from_millis(100), "drain");
    let renewal = gate.admit_member("member", deadline, "renew");
    tokio::pin!(drain, renewal);
    assert!(futures_util::poll!(&mut drain).is_pending());
    assert!(futures_util::poll!(&mut renewal).is_pending());
    tokio::time::advance(Duration::from_millis(100)).await;
    drop(held);
    assert!(matches!(
        futures_util::poll!(&mut renewal),
        std::task::Poll::Ready(Ok(_))
    ));
    assert!(drain.await.is_err());
}

#[tokio::test(start_paused = true)]
async fn an_expired_normal_cannot_block_a_live_normal_or_take_a_fairness_turn() {
    for operation in ["start_agent", "renew_batch"] {
        let gate = MemberAdmission::new("member".into());
        let now = Instant::now();
        let deadline = now + Duration::from_secs(2);
        drop(
            gate.admit_member("member", deadline, "drain")
                .await
                .unwrap(),
        );
        let held = gate
            .admit_member("member", deadline, "renew")
            .await
            .unwrap();
        let expired = gate.admit_member("member", now + Duration::from_millis(100), "release");
        let live = gate.admit_member("member", deadline, operation);
        tokio::pin!(expired, live);
        assert!(futures_util::poll!(&mut expired).is_pending());
        assert!(futures_util::poll!(&mut live).is_pending());
        tokio::time::advance(Duration::from_millis(100)).await;
        drop(held);
        assert!(
            matches!(
                futures_util::poll!(&mut live),
                std::task::Poll::Ready(Ok(_))
            ),
            "{operation} waited for an expired release"
        );
        assert!(expired.await.is_err());
    }
}

#[tokio::test(start_paused = true)]
async fn an_unpolled_expiry_cannot_mask_the_next_timeout_wakeup() {
    let gate = Arc::new(MemberAdmission::new("member".into()));
    let now = Instant::now();
    let deadline = now + Duration::from_secs(2);
    let held = gate.acquire_for("member", deadline, false).await.unwrap();
    let stale = gate.admit_member("member", now + Duration::from_millis(100), "drain");
    let second = gate.admit_member("member", now + Duration::from_millis(300), "renew_batch");
    tokio::pin!(stale, second);
    assert!(futures_util::poll!(&mut stale).is_pending());
    assert!(futures_util::poll!(&mut second).is_pending());
    tokio::time::advance(Duration::from_millis(120)).await;
    drop(held);

    // The renewal parks behind the second waiter while the first timer stays unpolled.
    let (parked, waiting) = tokio::sync::oneshot::channel();
    let renewal = tokio::spawn({
        let gate = gate.clone();
        async move {
            let request = gate.admit_member("member", deadline, "renew");
            tokio::pin!(request);
            assert!(futures_util::poll!(&mut request).is_pending());
            parked.send(()).unwrap();
            request.await
        }
    });
    waiting.await.unwrap();
    tokio::time::advance(Duration::from_millis(200)).await;
    assert!(second.await.is_err());
    assert!(renewal.await.unwrap().is_ok());
    assert!(stale.await.is_err());
}

#[tokio::test(start_paused = true)]
async fn maintenance_uses_earliest_deadline_then_arrival_while_normals_keep_their_turn() {
    let gate = MemberAdmission::new("member".into());
    let deadline = Instant::now() + Duration::from_secs(2);
    let held = gate
        .admit_member("member", deadline, "agent_checkpoint")
        .await
        .unwrap();
    let first = gate.admit_member("member", deadline, "renew");
    let later = gate.admit_member("member", deadline, "renew_batch");
    let urgent = gate.admit_member(
        "member",
        Instant::now() + Duration::from_millis(500),
        "drain",
    );
    let normal = gate.admit_member("member", deadline, "release");
    tokio::pin!(first, later, urgent, normal);
    assert!(futures_util::poll!(&mut first).is_pending());
    assert!(futures_util::poll!(&mut later).is_pending());
    assert!(futures_util::poll!(&mut urgent).is_pending());
    assert!(futures_util::poll!(&mut normal).is_pending());
    drop(held);

    // Poll in the opposite order to prove that executor wake order is immaterial.
    assert!(futures_util::poll!(&mut later).is_pending());
    assert!(futures_util::poll!(&mut first).is_pending());
    drop(urgent.await.unwrap());
    assert!(futures_util::poll!(&mut later).is_pending());
    drop(first.await.unwrap());
    assert!(futures_util::poll!(&mut later).is_pending());
    drop(normal.await.unwrap());
    assert!(later.await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn cancelling_queued_renewals_preserves_the_next_live_ticket() {
    let gate = MemberAdmission::new("member".into());
    let deadline = Instant::now() + Duration::from_secs(2);
    let held = gate.acquire_for("member", deadline, false).await.unwrap();
    let mut waiting = Vec::new();
    for _ in 0..100 {
        let mut request = Box::pin(gate.admit_member("member", deadline, "renew"));
        assert!(futures_util::poll!(&mut request).is_pending());
        waiting.push(request);
    }
    let mut last = waiting.pop().unwrap();
    let next = waiting.pop().unwrap();
    drop(held);
    drop(waiting);
    assert!(futures_util::poll!(&mut last).is_pending());
    drop(next.await.unwrap());
    assert!(last.await.is_ok());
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
    let renew_3 = admission.admit_member("member-a", deadline, "renew_lifecycle");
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
async fn a_held_member_keeps_its_queue_and_a_free_one_skips_expired_writers() {
    let queue = MemberQueue::new();
    let now = Instant::now();
    let expired = Waiter::new(&queue, now, None);
    let live = Waiter::new(&queue, now + Duration::from_secs(1), None);

    let mut state = queue.state.lock().unwrap();
    state.held = true;
    assert_eq!(state.next_if_free(now), None);
    assert_eq!(state.normal_queue.len(), 2);

    state.held = false;
    assert_eq!(state.next_if_free(now), Some(live.ticket));
    assert_eq!(state.normal_queue.len(), 1);
    drop(state);

    // The expired writer leaves a free member and hands its turn to the live one.
    let mut turn = Box::pin(live.ready.notified());
    assert!(futures_util::poll!(&mut turn).is_pending());
    drop(expired);
    assert!(futures_util::poll!(&mut turn).is_ready());
}

#[tokio::test(start_paused = true)]
async fn only_an_enabled_gate_and_a_named_member_take_permits() {
    let gate = MemberAdmission::new("member-a".into());
    let deadline = Instant::now() + Duration::from_secs(1);
    for (admission, member, admitted) in [
        (Some(&gate), "member-a", true),
        (Some(&gate), "", false),
        (None, "member-a", false),
    ] {
        assert_eq!(uses_admission(admission, member), admitted);
        let one = admit_write(admission, member, deadline, "release").await;
        assert_eq!(one.unwrap().is_some(), admitted);
        let all = admit_writes(admission, &["", member], deadline, "release").await;
        let names: Vec<_> = all.unwrap().iter().map(|p| p.member().to_owned()).collect();
        assert_eq!(names, if admitted { vec![member] } else { Vec::new() });
    }
}

#[tokio::test(start_paused = true)]
async fn a_timeout_on_the_second_member_releases_the_first() {
    let gate = MemberAdmission::new("local".into());
    let deadline = Instant::now() + Duration::from_secs(1);
    for (members, expected) in [
        (["", "peer"], "peer"),
        (["peer", ""], "peer"),
        (["local", ""], "local"),
    ] {
        let permits = admit_writes(Some(&gate), &members, deadline, "release")
            .await
            .unwrap();
        assert_eq!(permits.len(), 1);
        assert_eq!(permits[0].member(), expected);
    }
    let disabled = admit_writes(None, &["peer", "local"], deadline, "release")
        .await
        .unwrap();
    assert!(disabled.is_empty());
    let held = gate.admit_member("peer", deadline, "release").await.unwrap();
    let waiting = admit_writes(Some(&gate), &["peer", "local", "peer"], deadline, "release");
    tokio::pin!(waiting);
    assert!(futures_util::poll!(&mut waiting).is_pending());
    assert!(gate.lane("local").state.lock().unwrap().held);
    assert!(waiting.await.is_err());
    assert!(!gate.lane("local").state.lock().unwrap().held);
    assert!(gate.lane("peer").state.lock().unwrap().held);
    drop(held);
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
