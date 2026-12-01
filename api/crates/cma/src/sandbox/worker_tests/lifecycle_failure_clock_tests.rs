use super::harness::fenced_mongo::{Fixture, LeaseTiming};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, FencedTimeoutGuard, Outcome, PhaseBError, QuiescenceProof,
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use mongodb::bson::doc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

#[path = "work_retry_policy_tests.rs"]
mod work_retry_policy_tests;
pub(super) use work_retry_policy_tests::{
    assert_live_revival_renews_during_the_effect,
    assert_recovery_receipt_refuses_stale_fence_and_superseded_phase,
    assert_sealed_retirement_retries, assert_standalone_retry_after_lease_expiry,
};

pub(super) async fn assert_delayed_effect_retry_preserves_the_admission_clock() {
    let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
    let phases = fixture.store.sandbox_phases("reviving");
    let started_at = phases.server_time_ms().await.unwrap();
    let clock = AtomicI64::new(started_at);
    let now_ms = || clock.load(Ordering::Relaxed);
    let guard = FencedTimeoutGuard::new(&phases, &now_ms);
    let finished_at = started_at + 1_500;
    let retry_delay = Duration::from_secs(2);

    let outcome = guard
        .run(
            &fixture.ctx,
            async {
                clock.store(finished_at, Ordering::Relaxed);
                Err::<(), _>(PhaseBError::RetryAfter(retry_delay))
            },
            async |_| -> Result<Option<QuiescenceProof>, _> {
                panic!("recoverable effect failure is inside the admitted deadline")
            },
            async |()| panic!("failed effect must not publish"),
            async |_, _| panic!("retry must not publish rollback"),
        )
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::RetryScheduled);
    assert_eq!(fixture.read_lease().await, fixture.ctx.lease);
    let key = doc! { "_id": fixture.ctx.resource_id() };
    let retry = fixture.rows.find_one(key.clone()).await.unwrap().unwrap();
    assert_eq!(retry.get_i64("op_attempt").unwrap(), 1);
    assert_eq!(
        retry.get_i64("op_retry_at_ms").unwrap(),
        finished_at + 2_000
    );
    assert_eq!(retry.get_str("status").unwrap(), "reviving");
    assert!(!retry.contains_key("op_terminal_result"));
    assert_eq!(
        phases
            .commit_success_phase(&fixture.ctx, doc! { "$set": { "status": "active" } })
            .await
            .unwrap(),
        Confirmed::Superseded,
    );
    assert_eq!(fixture.read_lease().await.phase, OpExecPhase::Executing);
    assert_eq!(fixture.rows.find_one(key).await.unwrap(), Some(retry));
    fixture.drop_database().await;
}
