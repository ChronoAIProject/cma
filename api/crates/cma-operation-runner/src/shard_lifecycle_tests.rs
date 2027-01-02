use super::*;
use crate::agent_ownership::{
    test_support::MemoryOwnershipStore, Member, DEFAULT_MAX_OWNED_AGENTS, PROTOCOL_VERSION,
};
use futures_util::FutureExt;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

struct RecordingRouter {
    revised: bool,
    drained: AtomicBool,
}

impl ShardLifecyclePort for RecordingRouter {
    type View = Instant;

    fn replace_membership(
        &self,
        _: &MembershipUpdate,
        _: Instant,
    ) -> Result<PlacementChange, OwnershipError> {
        Ok(PlacementChange {
            revised: self.revised,
            wake_local_lanes: true,
        })
    }

    fn snapshot(&self, now: Instant) -> Option<Self::View> {
        Some(now + Duration::from_secs(5))
    }

    fn report_revision(&self, _: Option<&Self::View>, _: Instant) {}

    fn assigned(&self, _: &Self::View) -> bool {
        true
    }

    fn generation(&self, _: &Self::View) -> u64 {
        3
    }

    fn valid_until(&self, current: &Self::View) -> Instant {
        *current
    }

    fn drain(&self) {
        self.drained.store(true, Ordering::Release);
    }
}

#[tokio::test(start_paused = true)]
async fn lifecycle_and_lane_wakes_keep_distinct_observations() {
    let coordinator = OwnershipCoordinator::register(
        Arc::new(MemoryOwnershipStore::at_fixed_time(1)),
        Member {
            instance_id: "manager".into(),
            protocol: PROTOCOL_VERSION,
            relay_address: "http://manager.invalid".into(),
            expires_at_ms: 0,
            draining: false,
            owned_agents: 0,
            max_owned_agents: DEFAULT_MAX_OWNED_AGENTS,
        },
    )
    .await
    .unwrap();

    for revised in [false, true] {
        let router = Arc::new(RecordingRouter { revised, drained: AtomicBool::new(false) });
        let lane = Arc::new(Notify::new());
        let lifecycle = Arc::new(Notify::new());
        let (shutdown, stop) = watch::channel(false);
        let driver = tokio::spawn({
            let router = router.clone();
            let coordinator = coordinator.clone();
            let lane = lane.clone();
            let lifecycle = lifecycle.clone();
            async move {
                run_membership_updates(&*router, &coordinator, &[lane], Some(&lifecycle), stop).await;
            }
        });
        lifecycle.notified().await;
        assert_eq!(lane.notified().now_or_never().is_some(), revised);
        assert!(!router.drained.load(Ordering::Acquire));
        shutdown.send_replace(true);
        driver.await.unwrap();
        assert!(router.drained.load(Ordering::Acquire));
    }
}
