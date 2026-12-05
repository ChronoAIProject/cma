use std::sync::atomic::AtomicU32;

use super::*;

const WINDOW: Duration = Duration::from_secs(60);
const FP5: WarmPoolPoint = WarmPoolPoint::ReconcileBeforeProviderWrite;

fn hold(registry: &WarmPoolRegistry, selector: &'static str) -> tokio::task::JoinHandle<()> {
    let registry = registry.clone();
    tokio::spawn(async move { registry.reach(FP5, &[selector], Some(7)).await })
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
        .reach(WarmPoolPoint::LaneBeforePromote, &["pool-a"], None)
        .await;
    registry.reach(FP5, &["pool-b"], None).await;
    assert_eq!(Instant::now(), before);

    let held = hold(&registry, "pool-a");
    let arrival = arm.reached(before + WINDOW).await.unwrap();
    assert_eq!(
        arrival,
        WarmPoolArrival {
            point: FP5,
            op_fence: Some(7),
            selectors: vec!["pool-a".to_owned()],
        }
    );
    assert_eq!(arm.reached(before).await, Some(arrival));
    tokio::task::yield_now().await;
    assert!(!held.is_finished());
    // The arm holds one operation: the next one passes through.
    registry.reach(FP5, &["pool-a"], None).await;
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
    assert!(default.reached(started + WINDOW).await.is_some());
    work.await.unwrap();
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
    registry.reach(FP5, &["pool-0"], None).await;
    assert_eq!(Instant::now(), before);

    let released = registry.arm(FP5, "pool-1", WINDOW, None).unwrap();
    assert!(released.release());
    registry.reach(FP5, &["pool-1"], None).await;
    assert_eq!(Instant::now(), before);

    let expired = registry.arm(FP5, "pool-0", WINDOW, None).unwrap();
    tokio::time::advance(WINDOW).await;
    assert!(expired.reached(Instant::now() + WINDOW).await.is_none());
    let before = Instant::now();
    registry.reach(FP5, &["pool-0"], None).await;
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
                    Some(3),
                    Some(&*counter),
                )
                .await;
            // A later boundary offers only the claim key and Sandbox id.
            registry
                .reach(
                    WarmPoolPoint::AdoptBeforeTxn2,
                    &["claim-key", "sbx_1"],
                    Some(3),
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
