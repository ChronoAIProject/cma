use super::SealedFixture;
use crate::agent_manager::shard_router::DispatchRouting;
use crate::sandbox::native_retire::{RetireTarget, RetirementOutcome, RetirementPublication};
use crate::sandbox::worker::SandboxWorker;
use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::open_manager;
use crate::sandbox::worker_tests::retirement_checkpoint_tests::settle_single_retirement_home;
use crate::sandbox::worker_tests::Harness;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{AgentLogStore, AgentStore, SandboxStore};
use layer2_core::sandbox::{AgentLogKind, AgentStatus, Sandbox, SandboxStatus};
use mongodb::bson::DateTime;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_capture_worker_delivers_refusal_to_successor_parent() {
    Box::pin(exercise_successor_settlement()).await;
}

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn exercise_successor_settlement(
) {
    let fixture = SealedFixture::open("successor").await;
    let relay = "http://127.0.0.1:1";
    let (first, retiring_manager) =
        open_manager(&fixture.database, "fixture-retiring-manager", relay.into()).await;
    let (next, successor) =
        open_manager(&fixture.database, "fixture-successor-manager", relay.into()).await;
    let authority = retiring_manager
        .coordinator
        .acquire(&fixture.child.id)
        .await
        .unwrap()
        .unwrap();
    let request = fixture.request("fixture-retiring-manager");
    let RetirementOutcome::Sealed(receipt) = first.seal_retirement(&request).await.unwrap() else {
        panic!("first Manager must seal");
    };
    let committed = fixture.snapshot().await;
    let original_log = first.agent_log(&fixture.child.id, 0, 20).await.unwrap();
    assert_eq!(
        original_log
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::Deleted))
            .count(),
        1
    );
    authority.revoke();
    retiring_manager.drain().await.unwrap();
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let stale = RetireTarget {
        write_fence: receipt.op_fence - 1,
        ..target
    };
    let now = DateTime::now().timestamp_millis();
    let retention = Duration::from_secs(60);
    assert_eq!(
        first
            .publish_retirement(&stale, now, retention)
            .await
            .unwrap(),
        RetirementPublication::StaleFence
    );
    assert_eq!(
        next.publish_retirement(&target, now, retention)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(fixture.snapshot().await, committed);
    assert_eq!(
        next.seal_retirement(&fixture.request("fixture-successor-manager"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt.clone())
    );
    settle_single_retirement_home(
        &next,
        &receipt.sandbox_id,
        DateTime::now().timestamp_millis(),
    )
    .await;
    let worker = sealed_retirement_worker(next.clone()).await;
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &DispatchRouting::fixture())
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &DispatchRouting::fixture())
            .await
            .unwrap(),
        0
    );
    let done = next
        .get_sandbox(&receipt.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.status, SandboxStatus::Retired);
    assert!(done.lifecycle.home.unwrap().released);
    assert_eq!(
        next.get_agent(&fixture.child.id)
            .await
            .unwrap()
            .unwrap()
            .status,
        AgentStatus::Deleted
    );
    assert_eq!(
        next.agent_log(&fixture.child.id, 0, 20).await.unwrap(),
        original_log
    );
    assert_eq!(
        next.seal_retirement(&fixture.request("fixture-successor-manager"))
            .await
            .unwrap(),
        RetirementOutcome::Retired {
            receipt,
            purge_after: done.purge_after.unwrap()
        }
    );
    successor.drain().await.unwrap();
    fixture.database.drop().await.unwrap();
}

pub(crate) async fn restart_retirement_fixture(
    store: Arc<MongoSandboxStore>,
    _terminating: Option<&Sandbox>,
    _enabled: bool,
    _finality_proved: bool,
) -> Arc<SandboxWorker> {
    sealed_retirement_worker(store).await
}

pub(crate) async fn sealed_retirement_worker(store: Arc<MongoSandboxStore>) -> Arc<SandboxWorker> {
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    harness.worker.install_sealed_retirements(store).unwrap();
    harness.worker
}

pub(crate) async fn restart_retirement_capture_fixture(
    store: Arc<MongoSandboxStore>,
    terminating: Option<&Sandbox>,
) -> Arc<SandboxWorker> {
    restart_retirement_fixture(store, terminating, false, false).await
}
