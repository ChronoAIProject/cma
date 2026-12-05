//! G4: failpoint selectors, and FP5 holding a leased reconcile before its provider write.
use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus};

use super::super::failpoints::{candidate_selector, lane_selector};
use super::fakes::target;

#[test]
fn selectors_name_the_lane_and_only_a_staged_candidate() {
    assert_eq!(lane_selector(WarmPoolLane::Agent), "lane:agent");
    assert_eq!(lane_selector(WarmPoolLane::Machine), "lane:machine");
    let staged = target(
        WarmPoolLane::Machine,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Preparing,
        1,
        1,
    );
    assert_eq!(
        candidate_selector(&staged).as_deref(),
        Some("candidate:machine")
    );
    for (mode, status) in [
        (WarmPoolMode::LaneDefault, WarmPoolStatus::Active),
        (WarmPoolMode::OperatorCustom, WarmPoolStatus::Preparing),
        (WarmPoolMode::OnDemandCold, WarmPoolStatus::Preparing),
    ] {
        let other = target(WarmPoolLane::Agent, mode, status, 1, 0);
        assert_eq!(candidate_selector(&other), None, "{mode:?} {status}");
    }
}

#[cfg(feature = "qualification-hooks")]
#[tokio::test]
async fn fp5_holds_a_leased_reconcile_before_its_provider_write() {
    use std::sync::Arc;
    use std::time::Duration;

    use layer2_core::warm_pool::WarmPoolPoint;
    use tokio::time::Instant;

    use super::super::reconciler::PoolStep;
    use super::fakes::{Harness, MEMBER};
    use super::NOW;

    let harness = Harness::new();
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OperatorCustom,
        WarmPoolStatus::Active,
        31,
        2,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record);
    let arm = cma_qualification::warm_pool::global()
        .arm(
            WarmPoolPoint::ReconcileBeforeProviderWrite,
            &pool_id,
            Duration::from_secs(5),
            None,
        )
        .unwrap();
    let reconciler = Arc::new(harness.reconciler());
    let record = harness.store.target(&pool_id);
    let work = tokio::spawn({
        let reconciler = reconciler.clone();
        async move { reconciler.reconcile(&record, &[], MEMBER, NOW).await }
    });

    let arrival = arm
        .reached(Instant::now() + Duration::from_secs(5))
        .await
        .unwrap();
    let lease = harness.store.target(&pool_id).target.op_lease.unwrap();
    assert_eq!(arrival.op_fence, Some(lease.op_fence));
    assert_eq!(arrival.op_id.as_deref(), Some(lease.op_id.as_str()));
    assert_eq!(arrival.pool_id.as_deref(), Some(pool_id.as_str()));
    assert_eq!(harness.control.state().reconciles, 0);
    arm.release();
    assert_eq!(work.await.unwrap().unwrap(), PoolStep::Converged);
    assert_eq!(harness.control.state().reconciles, 1);
}
