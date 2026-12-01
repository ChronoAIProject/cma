use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
};
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use layer2_core::CompensationDebtKind;
use std::time::{Duration, SystemTime};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_runtime_retirement_seal_fences_the_original_close_writer() {
    let (client, name) = database("missing_runtime_stop").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (mut parent, mut tree, claimed) =
        claimed_agent_work_fixture(&store, "missing_runtime").await;
    let (_, _, unrelated) = claimed_agent_work_fixture(&store, "other_parent").await;
    let mut child = ready_publication_claim(claimed, "retained-conversation");
    child.status = AgentStatus::Ready;
    child.ready_at = Some(NOW.into());
    child.requested_stop_reason = Some(AgentStopReason::SandboxRetired);
    child.work.step = AgentWorkStep::CloseProcess;
    replace_agent_fixture(&store, &child).await;
    tree.transition(WorktreeStatus::Ready).unwrap();
    replace_worktree_fixture(&store, &tree).await;

    let home = native_home(&parent.id);
    parent.lifecycle.home = Some(Box::new(home.clone()));
    parent.lifecycle.runtime_generation_high_water = 1;
    parent.credential.current = None;
    parent.credential.delivered = false;
    let updated = store
        .sandboxes
        .update_one(
            doc! {"_id": parent.id.as_str()},
            doc! {"$set": crate::store::sandboxes::sandbox_replacement_fields(&parent).unwrap()},
        )
        .await
        .unwrap();
    assert_eq!(updated.matched_count, 1);
    assert!(parent.runtime.is_none());

    let now = SystemTime::now();
    let at = layer2_core::rfc3339_at(now);
    let backoff = layer2_core::rfc3339_at(now + Duration::from_secs(1800));
    let fence = child.work.lease.as_ref().unwrap().fence;
    let mut denied = child.clone();
    denied.work.retry("worker", fence, backoff.clone()).unwrap();
    denied.revision += 1;
    denied.updated_at.clone_from(&at);
    denied.conversation.last_seq += 1;
    let refusal = AgentWorkMutation {
        expected_agent_revision: child.revision,
        holder: "worker".into(),
        fence,
        agent: denied,
        worktree: None,
        appended_at: at.clone(),
        sandbox_event: None,
        agent_logs: vec![AgentLogKind::WorkStepFailed {
            step: AgentWorkStep::CloseProcess,
            failure: TypedFailure {
                class: "agent_cleanup_unavailable".into(),
                detail: "provider read refused".into(),
            },
        }],
    };
    let capacity = layer2_core::sandbox::store::plan_agent_cleanup_capacity_retry(
        &child, None, "worker", fence, &at, &backoff,
    )
    .unwrap();
    let before = store.agent_log(&child.id, 0, 20).await.unwrap();
    let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
    let request = RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retire-missing-runtime",
        member: "fixture-sealer",
        now_ms,
    };
    let RetirementOutcome::Sealed(receipt) = store
        .seal_retirement_with_wake(&request, |id, _| assert_eq!(id, &parent.id))
        .await
        .unwrap()
    else {
        panic!("the original parent must seal");
    };

    let peer = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        peer.commit_agent_work(refusal).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        peer.commit_agent_work(capacity).await,
        Err(SandboxStoreError::Conflict)
    );
    let closed = peer.get_agent(&child.id).await.unwrap().unwrap();
    assert_eq!(closed.status, AgentStatus::Deleted);
    assert_eq!(closed.worktree_id, child.worktree_id);
    assert!(closed.work.lease.is_none());
    assert_eq!(
        peer.get_agent(&unrelated.id).await.unwrap(),
        Some(unrelated)
    );
    assert_eq!(
        peer.get_worktree(&tree.id).await.unwrap().unwrap().status,
        WorktreeStatus::Removed
    );
    let after = peer.agent_log(&child.id, 0, 20).await.unwrap();
    assert!(after.starts_with(&before));
    assert_eq!(
        after
            .iter()
            .filter(|entry| matches!(entry.kind, AgentLogKind::Deleted))
            .count(),
        1
    );

    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let pending = peer
        .outbox_debts()
        .due_in(&[shard], now_ms, 10)
        .await
        .unwrap();
    let [debt] = pending.as_slice() else {
        panic!("missing runtime must preserve the original home obligation");
    };
    assert_eq!(debt.kind, CompensationDebtKind::HomeStorageRelease);
    assert_eq!(debt.origin_fence, Some(receipt.op_fence));
    let target = RetireTarget {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    };
    assert_eq!(
        peer.publish_retirement(&target, now_ms, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Pending
    );
    let held = peer.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(held.status, SandboxStatus::Retiring);
    assert_eq!(held.lifecycle.home.as_deref(), Some(&home));
    assert!(held.purge_after.is_none());
    assert_eq!(
        peer.seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap(),
        RetirementOutcome::Replayed(receipt)
    );
    assert_eq!(peer.agent_log(&child.id, 0, 20).await.unwrap(), after);
    client.database(&name).drop().await.unwrap();
}
