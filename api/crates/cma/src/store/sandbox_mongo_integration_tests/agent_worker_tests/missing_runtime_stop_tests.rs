use super::*;
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use layer2_core::sandbox::store::{
    AgentWorkPublication, AgentWorkPublicationLineage, AgentWorkPublicationParents,
    SandboxTransaction, SandboxTransactionStore,
};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_runtime_stop_resume_wakes_exact_child_and_fences_publication() {
    let (client, name) = database("missing_runtime_stop").await;
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.missing_runtime_stop_enabled = true;
    let mut cases = Vec::new();
    for suffix in ["missing_runtime", "overlap", "other_parent"] {
        let (mut parent, mut tree, agent) = claimed_agent_work_fixture(&store, suffix).await;
        let mut agent = ready_publication_claim(agent, "retained-conversation");
        agent.status = AgentStatus::Ready;
        agent.ready_at = Some(NOW.into());
        agent.requested_stop_reason = Some(AgentStopReason::SandboxRetired);
        let due = if suffix == "overlap" {
            NOW
        } else {
            "9999-12-31T23:59:59Z"
        };
        agent.work.schedule(AgentWorkStep::CloseProcess, due.into());
        agent.work.attempts = 13;
        replace_agent_fixture(&store, &agent).await;
        tree.transition(WorktreeStatus::Ready).unwrap();
        replace_worktree_fixture(&store, &tree).await;
        let previous = parent.revision;
        parent.begin_retirement(NOW.into()).unwrap();
        parent.lifecycle.home = Some(Box::new(native_home(&parent.id)));
        parent.lifecycle.runtime_generation_high_water = 1;
        parent.work.ready_at = "9999-12-31T23:59:59Z".into();
        parent.work.attempts = 13;
        store.save_sandbox(previous, parent.clone()).await.unwrap();
        cases.push((parent, tree, agent));
    }
    let (parent, tree, before) = cases.remove(0);
    let (overlap_parent, _, overlap_agent) = cases.remove(0);
    let (_, _, other) = cases.remove(0);
    let now = std::time::SystemTime::now();
    let at = layer2_core::rfc3339_at(now);
    let expires = layer2_core::rfc3339_at(now + std::time::Duration::from_secs(120));
    let overlap_claim = store
        .claim_agent_work(&overlap_agent.id, "worker", at.clone(), expires.clone())
        .await
        .unwrap()
        .unwrap();
    let lease = overlap_claim.work.lease.as_ref().unwrap();
    let backoff = layer2_core::rfc3339_at(now + std::time::Duration::from_secs(1800));
    let mut denied = overlap_claim.clone();
    denied
        .work
        .retry("worker", lease.fence, backoff.clone())
        .unwrap();
    denied.revision += 1;
    denied.updated_at.clone_from(&at);
    denied.conversation.last_seq += 1;
    let refusal = AgentWorkMutation {
        expected_agent_revision: overlap_claim.revision,
        holder: "worker".into(),
        fence: lease.fence,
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
        &overlap_claim,
        None,
        "worker",
        lease.fence,
        &at,
        &backoff,
    )
    .unwrap();
    resume(&store, overlap_parent, &at).await;
    assert_eq!(
        store.commit_agent_work(refusal).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.commit_agent_work(capacity).await,
        Err(SandboxStoreError::Conflict)
    );
    let expected_revision = parent.revision;
    let parent = resume(&store, parent, &at).await;
    drop(store);
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.missing_runtime_stop_enabled = true;
    let resumed_overlap = store.get_agent(&overlap_claim.id).await.unwrap().unwrap();
    assert!(resumed_overlap.work.lease.is_none());
    assert_eq!(resumed_overlap.work.ready_at, at);
    assert_eq!(resumed_overlap.work.attempts, overlap_claim.work.attempts);
    assert_eq!(
        resumed_overlap.conversation.last_seq,
        overlap_claim.conversation.last_seq
    );
    let fresh = store
        .claim_agent_work(
            &overlap_claim.id,
            "replacement",
            at.clone(),
            expires.clone(),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(at < backoff && fresh.work.ready_at == at);
    assert!(fresh.work.lease.as_ref().unwrap().fence > lease.fence);
    let woken = store.get_agent(&before.id).await.unwrap().unwrap();
    assert_eq!(woken.revision, before.revision + 1);
    assert_eq!(woken.work.ready_at, at);
    assert_eq!(woken.work.attempts, before.work.attempts);
    assert_eq!(store.get_agent(&other.id).await.unwrap(), Some(other));

    let claimed = store
        .claim_agent_work(&woken.id, "worker", at.clone(), expires)
        .await
        .unwrap()
        .unwrap();
    let workspace = store
        .get_workspace(&claimed.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    let mut next = claimed.clone();
    next.work
        .advance("worker", fence, AgentWorkStep::PublishStopped, at.clone())
        .unwrap();
    next.revision += 1;
    next.updated_at.clone_from(&at);
    next.conversation.last_seq += 1;
    let mutation = AgentWorkMutation {
        expected_agent_revision: claimed.revision,
        holder: "worker".into(),
        fence,
        agent: next.clone(),
        worktree: None,
        appended_at: at,
        sandbox_event: None,
        agent_logs: vec![AgentLogKind::WorkStepCompleted {
            step: AgentWorkStep::CloseProcess,
        }],
    };
    let mut parents = AgentWorkPublicationParents {
        sandbox_revision: expected_revision,
        workspace_revision: workspace.revision,
        worktree_revision: tree.revision,
        lineage: AgentWorkPublicationLineage::Authorized,
    };
    assert_eq!(
        store
            .try_publish_agent_work(mutation.clone(), parents)
            .await,
        Err(SandboxStoreError::Conflict)
    );
    parents.sandbox_revision = parent.revision;
    let mut stale_child = mutation.clone();
    stale_child.expected_agent_revision -= 1;
    assert_eq!(
        store.try_publish_agent_work(stale_child, parents).await,
        Ok(AgentWorkPublication::KnownAborted)
    );
    assert_eq!(store.get_agent(&claimed.id).await.unwrap(), Some(claimed));
    assert_eq!(
        store.try_publish_agent_work(mutation, parents).await,
        Ok(AgentWorkPublication::Published)
    );
    assert_eq!(store.get_agent(&next.id).await.unwrap(), Some(next));
    client.database(&name).drop().await.unwrap();
}

async fn resume(store: &MongoSandboxStore, mut parent: Sandbox, at: &str) -> Sandbox {
    let expected_revision = parent.revision;
    parent.work.schedule(SandboxWorkStep::StopAgents, at.into());
    parent.revision += 1;
    parent.updated_at = at.into();
    store
        .commit(SandboxTransaction::SaveSandboxAndAppend {
            command_revival: None,
            released_runtime: None,
            expected_revision,
            sandbox: Box::new(parent.clone()),
            event_at: at.into(),
            event: SandboxEventKind::StatusChanged {
                from: SandboxStatus::Retiring,
                to: SandboxStatus::Retiring,
            },
        })
        .await
        .unwrap();
    parent
}
