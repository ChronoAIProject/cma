use std::{sync::atomic::AtomicU32, task::Poll};

use super::*;

const WINDOW: Duration = Duration::from_secs(60);
const FP5: WarmPoolPoint = WarmPoolPoint::ReconcileBeforeProviderWrite;
const NONE: WarmPoolHolder<'static> = WarmPoolHolder {
    op_id: None,
    op_fence: None,
    claim_name: None,
    claim_uid: None,
    sandbox_id: None,
    pool_id: None,
};
const CLAIM: WarmPoolHolder<'static> = WarmPoolHolder {
    op_id: Some("op-3"),
    op_fence: Some(3),
    claim_name: Some("claim-name"),
    claim_uid: Some("claim-uid"),
    sandbox_id: Some("sbx_1"),
    pool_id: Some("pool-a"),
};

fn hold(
    registry: &WarmPoolRegistry,
    selector: &'static str,
) -> tokio::task::JoinHandle<Option<u64>> {
    let registry = registry.clone();
    tokio::spawn(async move {
        registry
            .reach(
                FP5,
                &[selector],
                WarmPoolHolder {
                    op_id: Some("op-7"),
                    op_fence: Some(7),
                    pool_id: Some(selector),
                    ..NONE
                },
            )
            .await
    })
}

struct Counter(AtomicU32);

impl Replay for Counter {
    fn replay(&self) -> ReplayFuture<'_> {
        Box::pin(async move {
            self.0.fetch_add(1, Ordering::SeqCst);
            true
        })
    }
}

#[tokio::test(start_paused = true)]
async fn only_the_selected_operation_is_held_and_only_until_release() {
    let registry = WarmPoolRegistry::default();
    let arm = registry.arm(FP5, "pool-a", WINDOW, None).unwrap();
    assert_eq!(
        registry.arm(FP5, "pool-a", WINDOW, None).err(),
        Some(WarmPoolArmError::AlreadyArmed)
    );
    // Another boundary or another operation passes straight through.
    let before = Instant::now();
    registry
        .reach(WarmPoolPoint::LaneBeforePromote, &["pool-a"], NONE)
        .await;
    registry.reach(FP5, &["pool-b"], NONE).await;
    assert_eq!(Instant::now(), before);

    let held = hold(&registry, "pool-a");
    let arrival = arm.reached(before + WINDOW).await.unwrap();
    assert_eq!(arrival.point, FP5);
    assert_eq!(arrival.op_id.as_deref(), Some("op-7"));
    assert_eq!(arrival.op_fence, Some(7));
    assert_eq!(arrival.pool_id.as_deref(), Some("pool-a"));
    assert_eq!(arrival.claim_name, None);
    assert_eq!(arrival.selectors, ["pool-a"]);
    assert_eq!(arrival.hold_ms, 30_000);
    assert!(arrival.reached_at_ms > 0);
    assert_eq!(arrival.release_at_ms, arrival.reached_at_ms + 30_000);
    assert_eq!(arm.reached(before).await, Some(arrival));
    tokio::task::yield_now().await;
    assert!(!held.is_finished());
    // The arm holds one operation: the next one passes through.
    registry.reach(FP5, &["pool-a"], NONE).await;
    assert_eq!(Instant::now(), before);
    assert!(arm.release());
    assert!(!arm.release());
    held.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn the_default_or_explicit_hold_ends_the_wait_and_a_dropped_arm_resumes_at_once() {
    let registry = WarmPoolRegistry::default();
    let started = Instant::now();
    let default = registry.arm(FP5, "pool-a", WINDOW, None).unwrap();
    let work = hold(&registry, "pool-a");
    let arrival = default.reached(started + WINDOW).await.unwrap();
    assert_eq!(arrival.hold_id, default.id());
    // The holder names the arm that held it.
    assert_eq!(work.await.unwrap(), Some(default.id()));
    assert_eq!(Instant::now(), started + DEFAULT_HOLD);

    // PE decision D3: an explicit hold of up to 180 s outlasts the default.
    let started = Instant::now();
    let long = registry.arm(FP5, "pool-b", WINDOW, Some(MAX_HOLD)).unwrap();
    assert_eq!(long.retire_at(), started + WINDOW + MAX_HOLD);
    let work = hold(&registry, "pool-b");
    assert!(long.reached(started + WINDOW).await.is_some());
    work.await.unwrap();
    assert_eq!(Instant::now(), started + MAX_HOLD);

    let dropped = registry.arm(FP5, "pool-c", WINDOW, None).unwrap();
    let work = hold(&registry, "pool-c");
    assert!(dropped.reached(Instant::now() + WINDOW).await.is_some());
    let before = Instant::now();
    drop(dropped);
    work.await.unwrap();
    assert_eq!(Instant::now(), before);
}

#[tokio::test(start_paused = true)]
async fn arms_are_bounded_and_unreached_arms_disarm_when_released_dropped_or_expired() {
    let registry = WarmPoolRegistry::default();
    for (window, hold) in [
        (Duration::ZERO, None),
        (MAX_REACH_WINDOW + Duration::from_millis(1), None),
        (WINDOW, Some(Duration::ZERO)),
        (WINDOW, Some(MAX_HOLD + Duration::from_millis(1))),
    ] {
        assert_eq!(
            registry.arm(FP5, "pool-a", window, hold).err(),
            Some(WarmPoolArmError::InvalidLifetime)
        );
    }
    assert_eq!(
        registry.arm(FP5, "", WINDOW, None).err(),
        Some(WarmPoolArmError::EmptySelector)
    );
    let arms: Vec<ArmedWarmPool> = (0..MAX_ARMS)
        .map(|index| {
            registry
                .arm(FP5, &format!("pool-{index}"), WINDOW, None)
                .unwrap()
        })
        .collect();
    assert_eq!(
        registry.arm(FP5, "pool-extra", WINDOW, None).err(),
        Some(WarmPoolArmError::AtCapacity)
    );
    drop(arms);
    let before = Instant::now();
    registry.reach(FP5, &["pool-0"], NONE).await;
    assert_eq!(Instant::now(), before);

    let released = registry.arm(FP5, "pool-1", WINDOW, None).unwrap();
    assert!(released.release());
    registry.reach(FP5, &["pool-1"], NONE).await;
    assert_eq!(Instant::now(), before);

    let expired = registry.arm(FP5, "pool-0", WINDOW, None).unwrap();
    tokio::time::advance(WINDOW).await;
    assert!(expired.reached(Instant::now() + WINDOW).await.is_none());
    let before = Instant::now();
    registry.reach(FP5, &["pool-0"], NONE).await;
    assert_eq!(Instant::now(), before);
    assert!(std::ptr::eq(global(), global()));
}

#[tokio::test(start_paused = true)]
async fn a_held_operation_replays_on_request_and_its_aliases_match_its_later_boundaries() {
    let registry = WarmPoolRegistry::default();
    let fp1 = registry
        .arm(WarmPoolPoint::ClaimAfterTxn1, "idem-key", WINDOW, None)
        .unwrap();
    let fp3 = registry
        .arm(WarmPoolPoint::AdoptBeforeTxn2, "idem-key", WINDOW, None)
        .unwrap();
    let counter = Arc::new(Counter(AtomicU32::new(0)));
    let work = tokio::spawn({
        let registry = registry.clone();
        let counter = counter.clone();
        async move {
            registry
                .reach_replayable(
                    WarmPoolPoint::ClaimAfterTxn1,
                    &["claim-key", "sbx_1", "idem-key"],
                    CLAIM,
                    Some(&*counter),
                )
                .await;
            // A later boundary offers only the claim key and Sandbox id.
            registry
                .reach(
                    WarmPoolPoint::AdoptBeforeTxn2,
                    &["claim-key", "sbx_1"],
                    CLAIM,
                )
                .await;
        }
    });
    let deadline = Instant::now() + WINDOW;
    let at_fp1 = fp1.reached(deadline).await.unwrap();
    assert_eq!(at_fp1.selectors, ["claim-key", "sbx_1", "idem-key"]);
    assert_eq!(fp1.replay(3, deadline).await, Some(3));
    assert_eq!(counter.0.load(Ordering::SeqCst), 3);
    assert!(fp1.release());
    let at_fp3 = fp3.reached(deadline).await.unwrap();
    assert_eq!(at_fp3.point, WarmPoolPoint::AdoptBeforeTxn2);
    assert_eq!(at_fp3.op_id.as_deref(), Some("op-3"));
    // Both boundaries of one claim report the same typed claim identity.
    for arrival in [&at_fp1, &at_fp3] {
        assert_eq!(arrival.op_fence, Some(3));
        assert_eq!(arrival.claim_name.as_deref(), Some("claim-name"));
        assert_eq!(arrival.claim_uid.as_deref(), Some("claim-uid"));
        assert_eq!(arrival.sandbox_id.as_deref(), Some("sbx_1"));
        assert_eq!(arrival.pool_id.as_deref(), Some("pool-a"));
    }
    assert!(fp3.release());
    work.await.unwrap();

    // Nothing held, nothing replayed; aliases taught by a client match too.
    let idle = registry.arm(FP5, "pool-x", WINDOW, None).unwrap();
    assert_eq!(idle.replay(1, deadline).await, None);
    assert_eq!(registry.alias("pool-x", &["pool-y", "pool-x", ""]), 1);
    assert_eq!(registry.alias("pool-unarmed", &["pool-y"]), 0);
    let work = hold(&registry, "pool-y");
    assert_eq!(idle.reached(deadline).await.unwrap().op_fence, Some(7));
    assert!(idle.release());
    work.await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn the_holder_reports_why_and_when_it_resumed() {
    let registry = WarmPoolRegistry::default();
    let hold_for = Some(Duration::from_secs(10));
    // A release resumes the holder before its hold ends.
    let released = registry.arm(FP5, "pool-a", WINDOW, hold_for).unwrap();
    let work = hold(&registry, "pool-a");
    let arrival = released.reached(Instant::now() + WINDOW).await.unwrap();
    assert_eq!(arrival.hold_ms, 10_000);
    assert_eq!(arrival.release_at_ms, arrival.reached_at_ms + 10_000);
    tokio::time::advance(Duration::from_secs(4)).await;
    assert!(released.release());
    let resume = released.resumed(Instant::now() + WINDOW).await.unwrap();
    work.await.unwrap();
    assert_eq!(resume.cause, WarmPoolResumeCause::Released);
    assert_eq!(resume.cause.as_str(), "released");
    assert_eq!(resume.held_ms, 4_000);
    assert!(resume.resumed_at_ms >= arrival.reached_at_ms);
    assert!(resume.resumed_mono_ms >= arrival.reached_mono_ms);
    assert_eq!(released.resume(), Some(resume));

    // An expired hold is reported as such, never as a release.
    let expired = registry.arm(FP5, "pool-b", WINDOW, hold_for).unwrap();
    let work = hold(&registry, "pool-b");
    assert!(expired.reached(Instant::now() + WINDOW).await.is_some());
    work.await.unwrap();
    let resume = expired.resumed(Instant::now()).await.unwrap();
    assert_eq!(resume.cause, WarmPoolResumeCause::HoldExpired);
    assert_eq!(resume.cause.as_str(), "hold_expired");
    assert_eq!(resume.held_ms, 10_000);

    // A released arm that nothing reached has no holder to report.
    let idle = registry.arm(FP5, "pool-c", WINDOW, None).unwrap();
    assert!(idle.release());
    assert_eq!(idle.resumed(Instant::now() + WINDOW).await, None);
}

/// Poll `holder` once without letting it run again until the caller does.
async fn poll_once<F: Future + ?Sized>(holder: Pin<&mut F>) -> Poll<F::Output> {
    let mut holder = Some(holder);
    std::future::poll_fn(|cx| Poll::Ready(holder.take().unwrap().poll(cx))).await
}

#[tokio::test(start_paused = true)]
async fn a_release_counts_by_when_it_was_issued_not_when_it_was_observed() {
    let registry = WarmPoolRegistry::default();
    let hold_for = Some(Duration::from_secs(10));
    for (offset_s, cause, held_ms) in [
        // Issued before the deadline but observed only after it, when the
        // timer is also ready: the release ended the hold.
        (4, WarmPoolResumeCause::Released, 12_000),
        // Issued exactly at the deadline, with both ready: the hold expired.
        (10, WarmPoolResumeCause::HoldExpired, 10_000),
        // Issued after the deadline, with both ready: the hold expired.
        (11, WarmPoolResumeCause::HoldExpired, 11_000),
    ] {
        let arm = registry.arm(FP5, "pool-a", WINDOW, hold_for).unwrap();
        let mut holder = std::pin::pin!(registry.reach(FP5, &["pool-a"], NONE));
        assert!(poll_once(holder.as_mut()).await.is_pending());
        assert!(arm.reached(Instant::now()).await.is_some());
        // The holder is not polled again until both branches are ready.
        tokio::time::advance(Duration::from_secs(offset_s)).await;
        assert!(arm.release());
        let observed_s = held_ms / 1_000;
        tokio::time::advance(Duration::from_secs(observed_s - offset_s)).await;
        holder.await;
        let resume = arm.resumed(Instant::now()).await.unwrap();
        assert_eq!(resume.cause, cause, "release issued at {offset_s}s");
        assert_eq!(resume.held_ms, held_ms);
    }
}
