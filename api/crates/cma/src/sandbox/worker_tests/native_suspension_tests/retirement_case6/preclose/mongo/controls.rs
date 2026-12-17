use super::SealedFixture;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::sandbox::worker_tests::retirement_checkpoint_tests::settle_single_retirement_home;
use crate::sandbox::worker_tests::{lifecycle_queue_tests, lifecycle_recovery_tests};
use crate::store::outbox_debts::ClaimOutcome;
use crate::store::MongoSandboxStore;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::{AgentStore, SandboxStore, WorkspaceStore};
use layer2_core::sandbox::{AgentStatus, AgentStopReason, SandboxStatus};
use mongodb::bson::{doc, DateTime, Document};
use std::time::{Duration, SystemTime};

pub(in crate::sandbox::worker_tests::native_suspension_tests) async fn exercise_agent_only_process_finality(
) {
    exercise_agent_stop(false).await;
}

async fn exercise_agent_stop(hold_debt: bool) {
    use crate::sandbox::live_agent_stopper::DurableAgentControlReceipt;
    use crate::sandbox::worker_tests::base_retirement::retirement_snapshot;
    use cma_am_mongo_primitives::guarded::{GuardedWriteError, TransitionOutcome};
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use layer3_adapter::wire::v4::{
        MutationProvenance, RuntimeIdentity, StopAgentPayload, StopAgentReceipt,
    };
    use layer3_adapter::wire::{FencedReceipt, FencedRequest};
    use layer3_adapter::AgentSlot;
    use mongodb::bson::{serialize_to_bson, serialize_to_document};

    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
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
    let binding = parent.runtime.as_mut().unwrap();
    let boot_id = "0123456789abcdef0123456789abcdef";
    binding.boot_id = Some(boot_id.into());
    let generation = binding.provision_generation.unwrap();
    let prior = parent.revision;
    parent.revision += 1;
    store.save_sandbox(prior, parent.clone()).await.unwrap();
    let now = SystemTime::now();
    let at = rfc3339_at(now);
    let mut target = lifecycle_queue_tests::ready_agent(&parent, now);
    target.conversation.runtime_generation = Some(generation);
    let workspace = lifecycle_recovery_tests::workspace_for(&target, now);
    store.create_workspace(workspace.clone()).await.unwrap();
    store.create_agent(target.clone()).await.unwrap();
    let mut sibling = lifecycle_queue_tests::ready_agent(&parent, now);
    sibling.workspace_id = workspace.id.clone();
    sibling.creation_key = "fixture-stopping-sibling".into();
    sibling.conversation.runtime_generation = Some(generation);
    store.create_agent(sibling.clone()).await.unwrap();
    target
        .request_stop(AgentStopReason::Owner, at.clone())
        .unwrap();
    let lease = ActiveOpLease::successor(
        None,
        "fixture-agent-stop".into(),
        MajorOpKind::StopAgent,
        "fixture-agent-owner".into(),
        DateTime::now().timestamp_millis(),
    )
    .unwrap();
    let agents = database.collection::<Document>("agents");
    let filter = doc! { "_id": target.id.as_str() };
    assert_eq!(agents.update_one(filter.clone(), doc! { "$set": {
        "status": "stopping", "revision": i64::try_from(target.revision).unwrap(),
        "record": serialize_to_bson(&target).unwrap(), "op_lease": serialize_to_document(&lease).unwrap(),
    }}).await.unwrap().matched_count, 1);
    let mut stopped = target.clone();
    stopped
        .transition(
            AgentStatus::Stopped,
            at.clone(),
            Some(AgentStopReason::Owner),
        )
        .unwrap();
    let fields = doc! {
        "status": "stopped", "revision": i64::try_from(stopped.revision).unwrap(),
        "record": serialize_to_bson(&stopped).unwrap(),
    };
    let provenance = MutationProvenance {
        originating_fence: lease.originating_fence(),
        runtime: RuntimeIdentity {
            sandbox_id: parent.id.to_string(),
            generation,
            boot_id: boot_id.into(),
            home_identity: member.home.attachment().unwrap().identity().unwrap(),
        },
        workspace_id: Some(workspace.id.to_string()),
    };
    let operation = lease
        .effect_keys(target.id.as_str())
        .supervisor_operation_key("stop_agent");
    let slot = AgentSlot::new(target.id.as_str());
    let request = FencedRequest::new_v4(
        lease.op_fence,
        StopAgentPayload {
            rt_op_id: operation.to_string(),
            slot: slot.clone(),
        },
        provenance.clone(),
    );
    let before = retirement_snapshot(&database, &parent).await;
    assert_eq!(before.hierarchy["agents"].len(), 2);
    assert!(before.debts.is_empty());
    let mut session = database.client().start_session().await.unwrap();
    for (fence, candidate_slot, live_processes) in [
        (lease.op_fence + 1, slot.clone(), 0),
        (lease.op_fence, AgentSlot::new(sibling.id.as_str()), 0),
        (lease.op_fence, slot.clone(), 1),
    ] {
        let response = FencedReceipt::new(
            fence,
            StopAgentReceipt {
                rt_op_id: operation.to_string(),
                slot: candidate_slot,
                live_processes,
            },
        );
        assert!(DurableAgentControlReceipt::stop(&request, response.clone()).is_err());
        let unqualified = DurableAgentControlReceipt::Stop {
            provenance: provenance.clone(),
            response,
        };
        session.start_transaction().await.unwrap();
        let result = store
            .publish_owner_stop_with_acknowledgement(
                &mut session,
                &target,
                &lease,
                &unqualified,
                at.clone(),
                fields.clone(),
            )
            .await;
        assert!(matches!(result, Err(GuardedWriteError::Invalid(_))));
        session.abort_transaction().await.unwrap();
        assert_eq!(retirement_snapshot(&database, &parent).await, before);
    }
    let exact = DurableAgentControlReceipt::stop(
        &request,
        FencedReceipt::new(
            lease.op_fence,
            StopAgentReceipt {
                rt_op_id: operation.to_string(),
                slot,
                live_processes: 0,
            },
        ),
    )
    .unwrap();
    session.start_transaction().await.unwrap();
    assert_eq!(
        store
            .publish_owner_stop_with_acknowledgement(
                &mut session,
                &target,
                &lease,
                &exact,
                at,
                fields,
            )
            .await
            .unwrap(),
        TransitionOutcome::Applied
    );
    session.commit_transaction().await.unwrap();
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
    expected
        .hierarchy
        .get_mut("agents")
        .unwrap()
        .retain(filter_target);
    after
        .hierarchy
        .get_mut("agents")
        .unwrap()
        .retain(filter_target);
    assert_eq!(after, expected);
    if let Some((parent, held_debts)) = held_retirement {
        assert_eq!(
            retirement_snapshot(&database, &parent).await.debts,
            held_debts
        );
    }
    assert_eq!(
        agents
            .find_one(filter)
            .await
            .unwrap()
            .unwrap()
            .get_str("status")
            .unwrap(),
        "stopped"
    );
    database.drop().await.unwrap();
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
