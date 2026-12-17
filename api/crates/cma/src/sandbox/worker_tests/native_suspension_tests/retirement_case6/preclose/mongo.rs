use super::*;
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::store::{AgentStore, SandboxStore};
use layer2_core::sandbox::Agent;

pub(in crate::sandbox::worker_tests::native_suspension_tests) mod composed;
mod consumption;
pub(in crate::sandbox::worker_tests::native_suspension_tests) mod controls;
mod delivery;
pub(in crate::sandbox::worker_tests::native_suspension_tests) mod process_crash;
pub(in crate::sandbox::worker_tests::native_suspension_tests) mod reachable_close;
mod starting_agent_tests;
pub(in crate::sandbox::worker_tests::native_suspension_tests::retirement_case6) use starting_agent_tests::exercise_worktree_intent;

pub(in crate::sandbox::worker_tests::native_suspension_tests) struct SealedFixture {
    pub(in crate::sandbox::worker_tests::native_suspension_tests) database: mongodb::Database,
    pub(in crate::sandbox::worker_tests::native_suspension_tests) store: MongoSandboxStore,
    pub(in crate::sandbox::worker_tests::native_suspension_tests) parent: Sandbox,
    pub(in crate::sandbox::worker_tests::native_suspension_tests) child: Agent,
}

impl SealedFixture {
    pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn open(
        label: &str,
    ) -> Self {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let sandbox_id = format!("sbx_b5b_{label}");
        let member = store.seed_native_retirement_fixture(&sandbox_id).await;
        let parent = store
            .get_sandbox(&member.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        let mut child = lifecycle_queue_tests::ready_agent(&parent, SystemTime::now());
        child.conversation.runtime_generation = member.runtime.provision_generation;
        store.create_agent(child.clone()).await.unwrap();
        Self {
            database,
            store,
            parent,
            child,
        }
    }

    pub(in crate::sandbox::worker_tests::native_suspension_tests) fn request<'a>(
        &'a self,
        member: &'a str,
    ) -> crate::sandbox::native_retire::RetireRequest<'a> {
        crate::sandbox::native_retire::RetireRequest {
            sandbox_id: &self.parent.id,
            owner: &self.parent.owner,
            op_id: "fixture-owner-retirement",
            member,
            now_ms: mongodb::bson::DateTime::now().timestamp_millis(),
        }
    }

    pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn seal(
        &self,
    ) -> crate::sandbox::native_retire::RetirementReceipt {
        use crate::sandbox::native_retire::RetirementOutcome;
        let RetirementOutcome::Sealed(receipt) = self
            .store
            .seal_retirement(&self.request("fixture-first-manager"))
            .await
            .unwrap()
        else {
            panic!("fixture must admit one initial seal");
        };
        receipt
    }

    pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn snapshot(
        &self,
    ) -> crate::sandbox::worker_tests::base_retirement::RetirementSnapshot {
        crate::sandbox::worker_tests::base_retirement::retirement_snapshot(
            &self.database,
            &self.parent,
        )
        .await
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn retirement_capture_bind_checks_claim_owner_and_ambiguous_commit() {
    crate::sandbox::worker_tests::native_suspension_tests::retirement_retry_tests::exercise_retirement_commit_uncertainty().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_capture_completes_after_revocation_and_cancelled_waiter() {
    use crate::sandbox::native_retire::RetirementOutcome;
    use crate::sandbox::worker_tests::native_suspension_tests::retirement_case6::open_manager;

    let fixture = SealedFixture::open("cancelled_waiter").await;
    let (store, manager) = open_manager(
        &fixture.database,
        "fixture-revoked-manager",
        "http://127.0.0.1:1".into(),
    )
    .await;
    let authority = manager
        .coordinator
        .acquire(&fixture.child.id)
        .await
        .unwrap()
        .unwrap();
    let sandbox = fixture.parent.clone();
    let (sent, received) = tokio::sync::oneshot::channel();
    let mut waiter = Box::pin(async move {
        let request = crate::sandbox::native_retire::RetireRequest {
            sandbox_id: &sandbox.id,
            owner: &sandbox.owner,
            op_id: "fixture-owner-retirement",
            member: "fixture-revoked-manager",
            now_ms: mongodb::bson::DateTime::now().timestamp_millis(),
        };
        let result = store.seal_retirement(&request).await.unwrap();
        sent.send(result).unwrap();
        std::future::pending::<()>().await;
    });
    let outcome = tokio::select! {
        result = tokio::time::timeout(Duration::from_secs(10), received) => result.unwrap().unwrap(),
        () = &mut waiter => unreachable!("the waiter must remain suspended after the seal"),
    };
    let RetirementOutcome::Sealed(receipt) = outcome else {
        panic!("seal must commit before cancellation");
    };
    let snapshot = fixture.snapshot().await;
    authority.revoke();
    drop(waiter);
    let survivor = MongoSandboxStore::open(fixture.database.client(), fixture.database.name())
        .await
        .unwrap();
    assert_eq!(
        survivor
            .seal_retirement(&fixture.request("fixture-survivor-manager"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(fixture.snapshot().await, snapshot);
    manager.drain().await.unwrap();
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_capture_proves_lost_observation_acknowledgement() {
    use crate::sandbox::native_retire::RetirementOutcome;

    let fixture = SealedFixture::open("unobserved_reply").await;
    let request = fixture.request("fixture-original-manager");
    let (sent, received) = tokio::sync::oneshot::channel::<()>();
    drop(received);
    let result = fixture
        .store
        .seal_retirement_with_wake(&request, |_, _| assert!(sent.send(()).is_err()))
        .await
        .unwrap();
    let RetirementOutcome::Sealed(receipt) = result else {
        panic!("initial seal must commit");
    };
    let committed = fixture.snapshot().await;
    let fresh = MongoSandboxStore::open(fixture.database.client(), fixture.database.name())
        .await
        .unwrap();
    assert_eq!(
        fresh
            .seal_retirement(&fixture.request("fixture-restarted-manager"))
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(fixture.snapshot().await, committed);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owned_preclose_challenge_refusal_seals_capture_without_dispatching_close() {
    Box::pin(super::owned_preclose_challenge_refusal_seals_capture_without_dispatching_close())
        .await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn reachable_retirement_receiver_brings_only_its_failed_close_due() {
    Box::pin(super::super::receiver_tests::reachable_retirement_receiver_brings_only_its_failed_close_due()).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn alternating_ownership_challenges_keep_retirement_on_graceful_close() {
    Box::pin(super::super::receiver_tests::alternating_ownership_challenges_keep_retirement_on_graceful_close()).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_removes_workspace_after_stopping_an_agent_with_first_worktree_debt() {
    Box::pin(super::super::starting_worktree_cleanup::retirement_removes_workspace_after_stopping_an_agent_with_first_worktree_debt()).await;
}
