//! The provider dispatch permit orders mutation and retirement on the
//! target row. Member A is the attempt; member B retires the pool. Whichever
//! edge commits first, no provider mutation of A's follows a Retired target,
//! and only A's own definitive completion clears A's permit.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use layer2_core::warm_pool::{PoolMutationPermit, WarmPoolLane, WarmPoolMode, WarmPoolStatus};
use layer3_adapter::agent_sandbox::ProviderWrite;

use super::super::ports::{PoolStore, PoolTargetRecord, PoolTransition};
use super::super::reconciler::PoolStep;
use super::fake_store::StoreState;
use super::fakes::{target, Gate, Harness, ProviderPool, MEMBER};
use super::NOW;

const SECOND: &str = "cma-1";

fn active(harness: &Harness, version: u32, replicas: u32) -> String {
    let record = target(
        WarmPoolLane::Agent,
        WarmPoolMode::LaneDefault,
        WarmPoolStatus::Active,
        version,
        replicas,
    );
    let pool_id = record.target.pool_id.clone();
    harness.store.insert(record);
    pool_id
}

/// Start A's reconcile at `now_ms`, held by `gate` after its admission and
/// before any provider mutation.
async fn hold_member_a(
    harness: &Harness,
    pool_id: &str,
    gate: &Gate,
    now_ms: i64,
) -> tokio::task::JoinHandle<Result<PoolStep, super::super::ports::WarmPoolV2Error>> {
    harness.control.state().gate = Some(gate.clone());
    let reconciler = Arc::new(harness.reconciler());
    let record = harness.store.target(pool_id);
    let work =
        tokio::spawn(async move { reconciler.reconcile(&record, &[], MEMBER, now_ms).await });
    let reached = tokio::time::timeout(Duration::from_secs(5), gate.reached.notified());
    reached.await.unwrap();
    work
}

async fn begin_draining(harness: &Harness, pool_id: &str, now_ms: i64) {
    let edge = PoolTransition {
        expected_selected: None,
        pool_id,
        expected_revision: harness.store.target(pool_id).revision,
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

/// A's permit is still recorded and nothing moved: the pool stays Draining,
/// with no retirement call and no provider reconcile beyond `calls`.
fn assert_still_waiting(
    harness: &Harness,
    pool_id: &str,
    permit: &PoolMutationPermit,
    calls: usize,
) {
    assert_eq!(harness.store.state().permits[pool_id], *permit);
    let status = harness.store.target(pool_id).target.status;
    assert_eq!(status, WarmPoolStatus::Draining);
    let provider = harness.control.state();
    assert_eq!((provider.reconciles, provider.retires), (calls, 0));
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
    let work = hold_member_a(&harness, &pool_id, &gate, NOW).await;
    let permit = harness.store.state().permits[&pool_id].clone();
    assert_eq!(permit.owner_member, MEMBER);
    begin_draining(&harness, &pool_id, NOW + 10_000).await;

    for later in [NOW + 10_000, NOW + 600_000] {
        let step = second_member(&harness, &pool_id, later).await;
        assert_eq!(step, PoolStep::WaitingForMutation);
    }
    let removing = PoolTransition {
        expected_selected: None,
        pool_id: &pool_id,
        expected_revision: harness.store.target(&pool_id).revision,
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

/// A renewed lease keeps its fence, so the pool can
/// carry that fence before the permit is issued. A's first attempt fails at
/// the provider and keeps its lease, while the pool already carries the fence
/// (an earlier write at that fence applied). A renews at the same fence, is
/// admitted and is held before its first provider read. Past A's lease and
/// seeing the pool at A's fence, B still cannot clear A's permit or begin
/// removal. Only A's own completion clears it, and only then does B retire.
#[tokio::test]
async fn removal_waits_for_a_held_permit_although_the_pool_already_carries_its_fence() {
    let harness = Harness::new();
    let pool_id = active(&harness, 65, 10);
    harness.control.provide(&pool_id, 0, 0);
    harness.control.state().unavailable = Some("provider unavailable".into());
    let record = harness.store.target(&pool_id);
    let reconciler = harness.reconciler();
    let first = reconciler.reconcile(&record, &[], MEMBER, NOW).await;
    assert!(matches!(first.unwrap(), PoolStep::Failed(_)));
    let retained = harness.store.target(&pool_id).target.op_lease.unwrap();
    {
        let mut provider = harness.control.state();
        provider.unavailable = None;
        provider.pools.get_mut(&pool_id).unwrap().op_fence = retained.op_fence;
    }
    let calls = harness.control.state().reconciles;

    let gate = Gate::default();
    let work = hold_member_a(&harness, &pool_id, &gate, NOW + 1_000).await;
    let permit = harness.store.state().permits[&pool_id].clone();
    assert_eq!(permit.op_fence, retained.op_fence);
    let carried = harness.control.state().pools[&pool_id].op_fence;
    assert_eq!(carried, permit.op_fence);
    begin_draining(&harness, &pool_id, NOW + 10_000).await;

    for later in [NOW + 10_000, NOW + 600_000] {
        let step = second_member(&harness, &pool_id, later).await;
        assert_eq!(step, PoolStep::WaitingForMutation);
    }
    let removing = PoolTransition {
        expected_selected: None,
        pool_id: &pool_id,
        expected_revision: harness.store.target(&pool_id).revision,
        from: WarmPoolStatus::Draining,
        to: WarmPoolStatus::Removing,
        expected_op_fence: None,
        retire_eligible_after_ms: None,
        now_ms: NOW + 600_000,
    };
    assert!(!harness.store.transition_pool(&removing).await.unwrap());
    assert_still_waiting(&harness, &pool_id, &permit, calls);

    gate.release.notify_one();
    assert_eq!(work.await.unwrap().unwrap(), PoolStep::Converged);
    assert!(harness.store.state().permits.is_empty());
    assert_eq!(harness.control.state().reconciles, calls + 1);
    assert_eq!(harness.control.state().retires, 0);
    let steps = retire_as_second_member(&harness, &pool_id, NOW + 700_000).await;
    assert_eq!(steps.first(), Some(&PoolStep::Converged));
    assert_stays_retired(&harness, &pool_id, NOW + 800_000).await;
}

/// A is cancelled after admission, before its mutation: its member is lost.
/// Its permit is kept however late B runs, and also once the pool carries
/// A's fence and target, which cannot show that A sends nothing more. B
/// neither writes nor removes, and reports `waiting_mutation` on every pass.
#[tokio::test]
async fn a_cancelled_reconcile_keeps_removal_waiting_although_the_pool_shows_its_fence() {
    let harness = Harness::new();
    let pool_id = active(&harness, 63, 10);
    harness.control.provide(&pool_id, 1, 1);
    let gate = Gate::default();
    let work = hold_member_a(&harness, &pool_id, &gate, NOW).await;
    work.abort();
    assert!(work.await.unwrap_err().is_cancelled());
    let permit = harness.store.state().permits[&pool_id].clone();
    begin_draining(&harness, &pool_id, NOW + 10_000).await;

    for later in [NOW + 10_000, NOW + 600_000] {
        let step = second_member(&harness, &pool_id, later).await;
        assert_eq!(step, PoolStep::WaitingForMutation);
    }
    assert_still_waiting(&harness, &pool_id, &permit, 0);

    let shown = ProviderPool {
        binding: None,
        desired: permit.target_replicas,
        ready: 1,
        op_fence: permit.op_fence,
        deleting: false,
    };
    harness.control.state().pools.insert(pool_id.clone(), shown);
    for later in [NOW + 700_000, NOW + 800_000] {
        let step = second_member(&harness, &pool_id, later).await;
        assert_eq!(step, PoolStep::WaitingForMutation);
    }
    assert_still_waiting(&harness, &pool_id, &permit, 0);
}

/// A's create is sent but never answered: the pool's, or the guarded
/// NetworkPolicy's that Layer 3 sends once. Its permit is kept, the Removing
/// edge refuses and the pool waits in Draining, also once a pool of that name
/// exists at A's fence: a read of the same name cannot show which write
/// created it.
#[tokio::test]
async fn an_unanswered_create_keeps_its_permit_and_blocks_removal() {
    for create in [
        ProviderWrite::PoolCreate,
        ProviderWrite::NetworkPolicyCreate,
    ] {
        let harness = Harness::new();
        let pool_id = active(&harness, 64, 2);
        harness.control.state().unanswered = Some(create);
        let record = harness.store.target(&pool_id);
        let reconciler = harness.reconciler();
        let step = reconciler.reconcile(&record, &[], MEMBER, NOW).await;
        assert!(matches!(step.unwrap(), PoolStep::Failed(_)), "{create:?}");
        let permit = harness.store.state().permits[&pool_id].clone();
        harness.control.state().unanswered = None;
        begin_draining(&harness, &pool_id, NOW + 10_000).await;

        for later in [NOW + 10_000, NOW + 600_000] {
            let step = second_member(&harness, &pool_id, later).await;
            assert_eq!(step, PoolStep::WaitingForMutation, "{create:?}");
        }
        let removing = PoolTransition {
            expected_selected: None,
            pool_id: &pool_id,
            expected_revision: harness.store.target(&pool_id).revision,
            from: WarmPoolStatus::Draining,
            to: WarmPoolStatus::Removing,
            expected_op_fence: Some(permit.op_fence),
            retire_eligible_after_ms: None,
            now_ms: NOW + 600_000,
        };
        assert!(!harness.store.transition_pool(&removing).await.unwrap());
        assert_still_waiting(&harness, &pool_id, &permit, 1);

        let landed = ProviderPool {
            binding: None,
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
        for later in [NOW + 700_000, NOW + 800_000] {
            let step = second_member(&harness, &pool_id, later).await;
            assert_eq!(step, PoolStep::WaitingForMutation, "{create:?}");
        }
        assert_still_waiting(&harness, &pool_id, &permit, 1);
    }
}
