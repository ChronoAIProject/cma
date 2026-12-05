//! Item 17: provider dispatch is ordered with retirement by the permit on the
//! target row. Member A is the attempt; member B retires the pool. Whichever
//! edge commits first, no provider mutation of A's follows a Retired target.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use layer2_core::warm_pool::{WarmPoolLane, WarmPoolMode, WarmPoolStatus};

use super::super::ports::{PoolStore, PoolTargetRecord, PoolTransition};
use super::super::reconciler::PoolStep;
use super::fake_store::StoreState;
use super::fakes::{target, Gate, Harness, ProviderPool, MEMBER};
use super::NOW;

const SECOND: &str = "cma-1";

fn active(harness: &Harness, version: u32, replicas: u32) -> String {
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::OperatorCustom,
        WarmPoolStatus::Active,
        version,
        replicas,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record);
    pool_id
}

/// Start A's reconcile, held by `gate` inside the provider call.
async fn hold_member_a(
    harness: &Harness,
    pool_id: &str,
    gate: &Gate,
) -> tokio::task::JoinHandle<Result<PoolStep, super::super::ports::WarmPoolV2Error>> {
    harness.control.state().gate = Some(gate.clone());
    let reconciler = Arc::new(harness.reconciler());
    let record = harness.store.target(pool_id);
    let work = tokio::spawn(async move { reconciler.reconcile(&record, &[], MEMBER, NOW).await });
    let reached = tokio::time::timeout(Duration::from_secs(5), gate.reached.notified());
    reached.await.unwrap();
    work
}

async fn begin_draining(harness: &Harness, pool_id: &str, now_ms: i64) {
    let edge = PoolTransition {
        pool_id,
        from: WarmPoolStatus::Active,
        to: WarmPoolStatus::Draining,
        expected_op_fence: None,
        retire_eligible_after_ms: None,
        now_ms,
    };
    assert!(harness.store.transition_pool(&edge).await.unwrap());
}

async fn second_member(harness: &Harness, pool_id: &str, now_ms: i64) -> PoolStep {
    let record = harness.store.target(pool_id);
    let reconciler = harness.reconciler();
    reconciler
        .reconcile(&record, &[], SECOND, now_ms)
        .await
        .unwrap()
}

/// B drives the pool to Retired; the steps it took, in order.
async fn retire_as_second_member(harness: &Harness, pool_id: &str, now_ms: i64) -> Vec<PoolStep> {
    let mut steps = Vec::new();
    for _ in 0..8 {
        let step = second_member(harness, pool_id, now_ms).await;
        steps.push(step.clone());
        if step == PoolStep::Retired {
            return steps;
        }
    }
    panic!("{pool_id} did not retire: {steps:?}");
}

/// After Retired: nothing further reaches the provider and the tombstone and
/// the provider's absence both stay as retirement left them.
async fn assert_stays_retired(harness: &Harness, pool_id: &str, now_ms: i64) {
    let tombstone = harness.store.target(pool_id);
    assert_eq!(tombstone.target.status, WarmPoolStatus::Retired);
    assert_eq!(tombstone.target.op_lease, None);
    let calls = harness.control.state().reconciles;
    assert_eq!(
        second_member(harness, pool_id, now_ms).await,
        PoolStep::Steady
    );
    let provider = harness.control.state();
    assert_eq!(provider.reconciles, calls);
    assert!(!provider.pools.contains_key(pool_id));
    assert!(!provider.templates.contains(pool_id));
    drop(provider);
    assert_eq!(harness.store.target(pool_id), tombstone);
    assert!(harness.store.state().permits.is_empty());
}

/// Retirement commits after A's read but before its admission: the admission
/// is refused and A reaches no provider, the absent-pool create included.
#[tokio::test]
async fn retirement_committed_before_admission_reaches_no_provider() {
    let harness = Harness::new();
    let pool_id = active(&harness, 61, 10);
    let retired = Arc::new(Mutex::new(None::<PoolTargetRecord>));
    let tombstone = retired.clone();
    let retiring = pool_id.clone();
    harness.store.state().before_admit = Some(Box::new(move |state: &mut StoreState| {
        let record = state.targets.get_mut(&retiring).unwrap();
        record.target.status = WarmPoolStatus::Retired;
        record.target.op_lease = None;
        record.last_op_fence += 2;
        *tombstone.lock().unwrap() = Some(record.clone());
    }));

    let record = harness.store.target(&pool_id);
    let reconciler = harness.reconciler();
    let step = reconciler.reconcile(&record, &[], MEMBER, NOW).await;
    assert_eq!(step.unwrap(), PoolStep::Superseded);

    let provider = harness.control.state();
    assert_eq!(provider.reconciles, 0);
    assert!(provider.pools.is_empty() && provider.templates.is_empty());
    drop(provider);
    let retired = retired.lock().unwrap().clone().unwrap();
    assert_eq!(harness.store.target(&pool_id), retired);
    let store = harness.store.state();
    assert_eq!(store.record_reconciles, 0);
    assert!(store.permits.is_empty());
}

/// A is admitted and held before its provider mutation. B cannot begin
/// removal, the Removing edge itself refuses, and lease expiry does not
/// release it. Once A's write is answered its permit settles and B retires.
#[tokio::test]
async fn removal_waits_for_an_admitted_reconcile_until_it_settles() {
    let harness = Harness::new();
    let pool_id = active(&harness, 62, 10);
    harness.control.provide(&pool_id, 0, 0);
    let gate = Gate::default();
    let work = hold_member_a(&harness, &pool_id, &gate).await;
    let permit = harness.store.state().permits[&pool_id].clone();
    assert_eq!(permit.owner_member, MEMBER);
    begin_draining(&harness, &pool_id, NOW + 10_000).await;

    for later in [NOW + 10_000, NOW + 600_000] {
        let step = second_member(&harness, &pool_id, later).await;
        assert_eq!(step, PoolStep::WaitingForMutation);
    }
    let removing = PoolTransition {
        pool_id: &pool_id,
        from: WarmPoolStatus::Draining,
        to: WarmPoolStatus::Removing,
        expected_op_fence: Some(permit.op_fence),
        retire_eligible_after_ms: None,
        now_ms: NOW + 600_000,
    };
    assert!(!harness.store.transition_pool(&removing).await.unwrap());
    assert_eq!(harness.control.state().retires, 0);
    assert_eq!(harness.control.state().reconciles, 0);
    let held = harness.store.target(&pool_id);
    assert_eq!(held.target.status, WarmPoolStatus::Draining);
    assert_eq!(harness.store.state().permits[&pool_id], permit);

    gate.release.notify_one();
    assert_eq!(work.await.unwrap().unwrap(), PoolStep::Converged);
    assert!(harness.store.state().permits.is_empty());
    // A's write is answered before any retirement step.
    assert_eq!(harness.control.state().reconciles, 1);
    assert_eq!(harness.control.state().retires, 0);

    let steps = retire_as_second_member(&harness, &pool_id, NOW + 700_000).await;
    assert_eq!(steps.first(), Some(&PoolStep::Converged));
    assert_eq!(harness.control.state().reconciles, 2);
    assert_stays_retired(&harness, &pool_id, NOW + 800_000).await;
}

/// A is cancelled after admission, before its mutation: its member is lost.
/// Its permit stays however late B runs, so B neither writes nor removes.
/// Once the provider shows A's reconcile applied, B clears it and retires.
#[tokio::test]
async fn a_cancelled_reconcile_blocks_removal_until_the_provider_shows_it_applied() {
    let harness = Harness::new();
    let pool_id = active(&harness, 63, 10);
    harness.control.provide(&pool_id, 1, 1);
    let gate = Gate::default();
    let work = hold_member_a(&harness, &pool_id, &gate).await;
    work.abort();
    assert!(work.await.unwrap_err().is_cancelled());
    let permit = harness.store.state().permits[&pool_id].clone();
    begin_draining(&harness, &pool_id, NOW + 10_000).await;

    for later in [NOW + 10_000, NOW + 600_000] {
        assert_eq!(
            second_member(&harness, &pool_id, later).await,
            PoolStep::Busy
        );
    }
    assert_eq!(harness.control.state().reconciles, 0);
    assert_eq!(harness.store.state().permits[&pool_id], permit);
    assert_eq!(
        harness.store.target(&pool_id).target.status,
        WarmPoolStatus::Draining
    );

    // A's request lands late: the pool now carries A's fence and target.
    harness.control.state().pools.insert(
        pool_id.clone(),
        ProviderPool {
            desired: permit.target_replicas,
            ready: 1,
            op_fence: permit.op_fence,
            deleting: false,
        },
    );
    let later = NOW + 700_000;
    assert_eq!(
        second_member(&harness, &pool_id, later).await,
        PoolStep::Busy
    );
    assert!(harness.store.state().permits.is_empty());
    let steps = retire_as_second_member(&harness, &pool_id, later).await;
    assert_eq!(steps.first(), Some(&PoolStep::Converged));
    assert_stays_retired(&harness, &pool_id, NOW + 800_000).await;
}

/// A's create of the absent pool is sent but never answered. Its permit is
/// kept and the pool waits in Draining until the provider shows the create.
#[tokio::test]
async fn an_unanswered_create_keeps_its_permit_and_blocks_removal() {
    let harness = Harness::new();
    let pool_id = active(&harness, 64, 2);
    harness.control.state().create_unanswered = true;
    let record = harness.store.target(&pool_id);
    let reconciler = harness.reconciler();
    let step = reconciler.reconcile(&record, &[], MEMBER, NOW).await;
    assert!(matches!(step.unwrap(), PoolStep::Failed(_)));
    let permit = harness.store.state().permits[&pool_id].clone();
    harness.control.state().create_unanswered = false;
    begin_draining(&harness, &pool_id, NOW + 10_000).await;

    for later in [NOW + 10_000, NOW + 600_000] {
        let step = second_member(&harness, &pool_id, later).await;
        assert_eq!(step, PoolStep::WaitingForMutation);
    }
    assert_eq!(harness.control.state().retires, 0);
    assert_eq!(harness.store.state().permits[&pool_id], permit);

    // The create lands: the pool and its template exist at A's fence.
    let landed = ProviderPool {
        desired: permit.target_replicas,
        ready: 0,
        op_fence: permit.op_fence,
        deleting: false,
    };
    harness
        .control
        .state()
        .pools
        .insert(pool_id.clone(), landed);
    harness.control.state().templates.insert(pool_id.clone());
    let later = NOW + 700_000;
    assert_eq!(
        second_member(&harness, &pool_id, later).await,
        PoolStep::Busy
    );
    assert!(harness.store.state().permits.is_empty());
    retire_as_second_member(&harness, &pool_id, later).await;
    assert_stays_retired(&harness, &pool_id, NOW + 800_000).await;
}
