use super::super::super::faults::RecordingRetirementProvider;
use super::super::super::support::open_manager;
use super::SealedFixture;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::worker_tests::retirement_checkpoint_tests::settle_single_retirement_home;
use crate::sandbox::worker_tests::{lifecycle_queue_tests, lifecycle_recovery_tests};
use crate::store::outbox_debts::ClaimOutcome;
use crate::store::MongoSandboxStore;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{AgentStore, SandboxStore, WorkspaceStore, WorktreeStore};
use layer2_core::sandbox::{AgentStatus, AgentStopReason, SandboxStatus};
use mongodb::bson::{doc, DateTime, Document};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

mod receiver;
use receiver::{RecordingStop, StopProof};

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn exercise_agent_only_process_finality(
) {
    exercise_agent_stop(false).await;
}

async fn exercise_agent_stop(hold_debt: bool) {
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::agent_skills::EmptyAgentSkillResolver;
    use crate::sandbox::agent_worker::{AgentWorker, AgentWorkerConfig, AgentWorkerDependencies};
    use crate::sandbox::live_agents::LiveAgentRegistry;
    use crate::sandbox::worker::fenced_timeout::{ExecError, Outcome};
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use cma_am_mongo_primitives::guarded::GuardedWriteError;
    use layer2_core::agent_ownership::AgentPlacementTarget;
    use layer2_core::sandbox::store::{
        AgentControlStore, AgentControlTarget, AgentStopRequest, SandboxStoreError,
    };
    use layer2_core::sandbox::{AgentOperationService, DurableAgentUpdateRecorder};

    const MEMBER: &str = "fixture-member";
    let (database, _) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let (store, manager) = open_manager(&database, MEMBER, "http://127.0.0.1:1".into()).await;
    let held_retirement = if hold_debt {
        let seed = store
            .seed_native_retirement_fixture("sbx_b5b_held_debt")
            .await;
        let now_ms = DateTime::now().timestamp_millis();
        let result = store
            .seal_retirement(&RetireRequest {
                sandbox_id: &seed.sandbox_id,
                owner: &seed.owner,
                op_id: "fixture-retire-for-capacity",
                member: "fixture-other-manager",
                now_ms,
            })
            .await
            .unwrap();
        assert!(matches!(result, RetirementOutcome::Sealed(_)));
        let debts = store.outbox_debts();
        let candidates = debts
            .due_in(
                &[layer2_core::sandbox_shard_id(seed.sandbox_id.as_str())],
                now_ms,
                1,
            )
            .await
            .unwrap();
        let [home] = candidates.as_slice() else {
            panic!("other Sandbox must retain a pending home debt");
        };
        assert!(matches!(
            debts
                .claim_in(home, "fixture-held-debt-claim", now_ms, now_ms + 60_000)
                .await
                .unwrap(),
            ClaimOutcome::Claimed(_)
        ));
        let parent = store.get_sandbox(&seed.sandbox_id).await.unwrap().unwrap();
        let debts = retirement_snapshot(&database, &parent).await.debts;
        assert_eq!(debts.len(), 1);
        Some((parent, debts))
    } else {
        None
    };
    let member = store
        .seed_native_retirement_fixture("sbx_b5b_agent_only")
        .await;
    let mut parent = store
        .get_sandbox(&member.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let provider = RecordingRetirementProvider::new(&mut parent).await;
    let binding = parent.runtime.as_ref().unwrap();
    let generation = binding.provision_generation.unwrap();
    let boot_id = binding.boot_id.clone().unwrap();
    let prior = parent.revision;
    parent.revision += 1;
    store.save_sandbox(prior, parent.clone()).await.unwrap();
    let now = SystemTime::now();
    let mut target = lifecycle_queue_tests::ready_agent(&parent, now);
    target.conversation.runtime_generation = Some(generation);
    let workspace = lifecycle_recovery_tests::workspace_for(&target, now);
    store.create_workspace(workspace.clone()).await.unwrap();
    store.create_agent(target.clone()).await.unwrap();
    store
        .create_worktree(layer2_core::sandbox::Worktree {
            id: target.worktree_id.clone(),
            workspace_id: workspace.id.clone(),
            sandbox_id: parent.id.clone(),
            owner: parent.owner.clone(),
            name: "wt-1".into(),
            path: format!("{}/.worktrees/wt-1", workspace.path),
            branch: "cma/wt-1".into(),
            base_commit: "a".repeat(40),
            status: layer2_core::sandbox::WorktreeStatus::Ready,
            agent_id: Some(target.id.clone()),
            revision: 1,
        })
        .await
        .unwrap();
    let mut sibling = lifecycle_queue_tests::ready_agent(&parent, now);
    sibling.workspace_id = workspace.id.clone();
    sibling.creation_key = "fixture-stopping-sibling".into();
    sibling.conversation.runtime_generation = Some(generation);
    store.create_agent(sibling.clone()).await.unwrap();
    let admitted = store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&target),
            reason: AgentStopReason::Owner,
            requested_at: rfc3339_at(now),
        })
        .await
        .unwrap();
    assert_eq!(admitted.agent().status, AgentStatus::Stopping);
    let receiver = Arc::new(RecordingStop::new(provider.adapter(), &sibling.id));
    let registry = Arc::new(LiveAgentRegistry::default());
    let worker = AgentWorker::new(
        AgentWorkerDependencies {
            store: store.clone(),
            adapter: receiver.clone(),
            skills: Arc::new(EmptyAgentSkillResolver),
            registry: registry.clone(),
            updates: DurableAgentUpdateRecorder::new(store.clone()),
            operations: AgentOperationService::new(store.clone(), registry),
        },
        AgentWorkerConfig::new(MEMBER, "test").with_ownership(Some(manager.coordinator.clone())),
    );
    let controls = worker.mongo_controls(store.clone());
    let routing = DispatchRouting::fixture();
    let view = routing.snapshot(tokio::time::Instant::now()).unwrap();
    let scope = view.work_scope().unwrap();
    let now = SystemTime::now();
    let candidates = controls
        .due_control_in(&scope, now, 2, &Default::default())
        .await
        .unwrap();
    let [candidate] = candidates.as_slice() else {
        panic!("only the selected Agent must be due for Stop");
    };
    assert_eq!(candidate.id, target.id);
    let authority = manager
        .coordinator
        .acquire_target(&AgentPlacementTarget {
            agent_id: target.id.clone(),
            sandbox_id: parent.id.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    let claim = authority
        .run(controls.claim_control_in(&scope, candidate, now, None))
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let lease = &claim.context.lease;
    let stopping = store.get_agent(&target.id).await.unwrap().unwrap();
    let completed_at = layer2_core::now_rfc3339();
    let mut proposed = stopping.clone();
    proposed
        .transition(
            AgentStatus::Stopped,
            completed_at.clone(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    let fields = doc! {
        "status": "stopped",
        "revision": i64::try_from(proposed.revision).unwrap(),
        "record": mongodb::bson::serialize_to_bson(&proposed).unwrap(),
    };

    let before = retirement_snapshot(&database, &parent).await;
    assert_eq!(before.hierarchy["agents"].len(), 2);
    assert!(before.debts.is_empty());
    for proof in [
        StopProof::WrongFence,
        StopProof::SiblingSlot,
        StopProof::LiveProcess,
    ] {
        receiver.reply_with(proof);
        assert!(matches!(
            authority.run(controls.run_control(&claim)).await.unwrap(),
            Err(ExecError::MismatchedProof)
        ));
        assert_eq!(retirement_snapshot(&database, &parent).await, before);
        let acknowledgement = receiver.last_acknowledgement();
        let mut tx = database.client().start_session().await.unwrap();
        tx.start_transaction().await.unwrap();
        let refused = authority
            .run(store.publish_owner_stop_with_acknowledgement(
                &mut tx,
                &stopping,
                lease,
                &acknowledgement,
                completed_at.clone(),
                fields.clone(),
            ))
            .await
            .unwrap();
        tx.abort_transaction().await.unwrap();
        assert!(matches!(
            refused,
            Err(GuardedWriteError::Invalid(ref reason))
                if reason == &SandboxStoreError::Conflict.to_string()
        ));
        assert_eq!(retirement_snapshot(&database, &parent).await, before);
    }
    receiver.reply_with(StopProof::Exact);
    assert!(matches!(
        authority
            .run(controls.run_control(&claim))
            .await
            .unwrap()
            .unwrap(),
        Outcome::Published
    ));
    receiver.assert_requests(&claim, &parent, &target.id);

    let stopped = store.get_agent(&target.id).await.unwrap().unwrap();
    assert_eq!(stopped.status, AgentStatus::Stopped);
    assert_eq!(stopped.stop_reason, Some(AgentStopReason::Owner));
    let sealed = store
        .read_owner_stop_acknowledgement(&stopped)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(sealed.stop.agent_id, target.id);
    assert_eq!(sealed.stop.originating_fence, lease.originating_fence());
    assert_eq!(sealed.stop.runtime.generation, generation);
    assert_eq!(sealed.stop.runtime.boot_id, boot_id);
    assert_eq!(
        sealed.conversation_id,
        target.conversation.conversation_id.unwrap()
    );
    assert_eq!(store.get_agent(&sibling.id).await.unwrap(), Some(sibling));
    let mut after = retirement_snapshot(&database, &parent).await;
    let filter_target = |row: &Document| row.get_str("_id").unwrap() != target.id.as_str();
    let mut expected = before;
    for snapshot in [&mut expected, &mut after] {
        snapshot
            .hierarchy
            .get_mut("agents")
            .unwrap()
            .retain(filter_target);
    }
    // Require the exact lineage writes as part of the full durable comparison.
    expect_stop_settlement(&mut expected.parent, &lease.op_id);
    for (collection, id) in [
        ("workspaces", target.workspace_id.as_str()),
        ("worktrees", target.worktree_id.as_str()),
    ] {
        let exact = expected
            .hierarchy
            .get_mut(collection)
            .unwrap()
            .iter_mut()
            .find(|row| row.get_str("_id").ok() == Some(id))
            .unwrap();
        expect_stop_settlement(exact, &lease.op_id);
    }
    assert_eq!(after, expected);
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(parent));
    if let Some((parent, held_debts)) = held_retirement {
        assert_eq!(
            retirement_snapshot(&database, &parent).await.debts,
            held_debts
        );
    }
    authority.revoke();
    manager.drain().await.unwrap();
    database.drop().await.unwrap();
}

fn expect_stop_settlement(row: &mut Document, operation_id: &str) {
    assert_eq!(
        row.get_str("last_agent_control_operation").unwrap(),
        operation_id
    );
    let sequence = row.get_i64("agent_control_write_sequence").unwrap();
    row.insert(
        "agent_control_write_sequence",
        sequence.checked_add(1).unwrap(),
    );
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_capture_at_capacity_allows_ordinary_agent_stop() {
    Box::pin(exercise_agent_stop(true)).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_with_deleted_children_preserves_cleanup_and_action_paths() {
    let fixture = SealedFixture::open("deleted_child").await;
    let at = rfc3339_at(SystemTime::now());
    let mut removed = fixture.child.clone();
    removed.id = layer2_core::AgentId::generate();
    removed.worktree_id = layer2_core::WorktreeId::generate();
    removed.creation_key = "fixture-already-removed".into();
    removed
        .transition(
            AgentStatus::Stopped,
            at.clone(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    removed.transition(AgentStatus::Deleted, at, None).unwrap();
    removed.revision = 1;
    fixture.store.create_agent(removed.clone()).await.unwrap();
    let receipt = fixture.seal().await;
    let sealed = fixture.snapshot().await;
    assert_eq!(sealed.hierarchy["agents"].len(), 2);
    assert!(sealed.hierarchy["agents"]
        .iter()
        .all(|row| row.get_str("status").unwrap() == "deleted"));
    assert_eq!(
        fixture.store.get_agent(&removed.id).await.unwrap(),
        Some(removed.clone())
    );
    let target = RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    let now = DateTime::now().timestamp_millis();
    assert_eq!(
        fixture
            .store
            .publish_retirement(&target, now, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    assert_eq!(fixture.snapshot().await, sealed);
    settle_single_retirement_home(&fixture.store, &fixture.parent.id, now).await;
    assert!(matches!(
        fixture
            .store
            .publish_retirement(&target, now, Duration::from_secs(60))
            .await
            .unwrap(),
        RetirementPublication::Retired { .. }
    ));
    let retired = fixture
        .store
        .get_sandbox(&fixture.parent.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.runtime.is_none());
    assert!(retired.lifecycle.home.unwrap().released);
    assert_eq!(
        fixture.store.get_agent(&removed.id).await.unwrap(),
        Some(removed)
    );
    fixture.database.drop().await.unwrap();
}
