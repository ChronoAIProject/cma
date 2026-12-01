use super::*;
use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
use crate::store::admission_wake_test_support::CommitGate;
use futures_util::FutureExt as _;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use std::time::Duration;

const RETIRE_AT_MS: i64 = 1_800_000_000_000;

async fn sibling(
    store: &MongoSandboxStore,
    original: &Agent,
    tree: &Worktree,
) -> (Agent, Worktree) {
    let mut agent = original.clone();
    let mut tree = tree.clone();
    agent.id = AgentId("agt_retirement_sibling".into());
    agent.revision = 1;
    agent.creation_key = "retirement-sibling".into();
    tree.id = WorktreeId("wkt_retirement_sibling".into());
    tree.agent_id = Some(agent.id.clone());
    tree.name = "wt-2".into();
    let (path, _) = tree.path.rsplit_once('/').unwrap();
    tree.path = format!("{path}/{}", tree.name);
    agent.worktree_id = tree.id.clone();
    store.create_worktree(tree.clone()).await.unwrap();
    store.create_agent(agent.clone()).await.unwrap();
    (agent, tree)
}

async fn children(
    store: &MongoSandboxStore,
    agents: &[Agent],
    trees: &[Worktree],
) -> (Vec<Agent>, Vec<Worktree>) {
    let mut observed_agents = Vec::new();
    let mut observed_trees = Vec::new();
    for agent in agents {
        observed_agents.push(store.get_agent(&agent.id).await.unwrap().unwrap());
    }
    for tree in trees {
        observed_trees.push(store.get_worktree(&tree.id).await.unwrap().unwrap());
    }
    (observed_agents, observed_trees)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_seal_fences_both_children_and_wakes_only_after_commit() {
    let gate = Arc::new(CommitGate::default());
    let client = gate.client().await;
    let (_, name) = database("retirement_child_seal").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, tree, agent) = claimed_agent_work_fixture(&store, "retirement_seal").await;
    let (sibling, sibling_tree) = sibling(&store, &agent, &tree).await;
    let agents = [agent, sibling];
    let trees = [tree, sibling_tree];
    let saved = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let before = children(&store, &agents, &trees).await;

    let writer = store.clone();
    let id = saved.id.clone();
    let owner = saved.owner.clone();
    let wakes = Arc::new(AtomicU64::new(0));
    let observed = wakes.clone();
    gate.arm();
    let task = tokio::spawn(async move {
        let request = RetireRequest {
            sandbox_id: &id,
            owner: &owner,
            op_id: "fixture-retire-children",
            member: "fixture-sealer",
            now_ms: RETIRE_AT_MS,
        };
        writer
            .seal_retirement_with_wake(&request, |sandbox, outcome| {
                assert_eq!(sandbox, &id);
                assert!(matches!(outcome, RetirementOutcome::Sealed(_)));
                observed.fetch_add(1, Ordering::SeqCst);
            })
            .await
    });

    tokio::time::timeout(Duration::from_secs(5), gate.entered.notified())
        .await
        .unwrap();
    let premature = wakes.load(Ordering::SeqCst);
    let parent_before_commit = store.get_sandbox(&saved.id).await.unwrap();
    let children_before_commit = children(&store, &agents, &trees).await;
    gate.release();

    let RetirementOutcome::Sealed(receipt) = task.await.unwrap().unwrap() else {
        panic!("expected one new retirement seal");
    };
    assert_eq!(premature, 0);
    assert_eq!(parent_before_commit, Some(saved.clone()));
    assert_eq!(children_before_commit, before);
    assert_eq!(wakes.load(Ordering::SeqCst), 1);

    let replacement = MongoSandboxStore::open(&client, &name).await.unwrap();
    let after = children(&replacement, &agents, &trees).await;
    for (original, agent) in before.0.iter().zip(&after.0) {
        assert_eq!(agent.id, original.id);
        assert_eq!(agent.status, AgentStatus::Deleted);
        assert_eq!(agent.revision, original.revision + 1);
        assert_eq!(agent.conversation.active_turn, None);
        assert_eq!(agent.worktree_id, original.worktree_id);
    }
    for (original, tree) in before.1.iter().zip(&after.1) {
        assert_eq!(tree.id, original.id);
        assert_eq!(tree.status, WorktreeStatus::Removed);
    }
    let row = replacement
        .sandboxes
        .find_one(doc! {"_id": saved.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "retiring");
    assert!(row.get_bool("owner_slot_released").unwrap());
    let lease = mongodb::bson::deserialize_from_document::<ActiveOpLease>(
        row.get_document("op_lease").unwrap().clone(),
    )
    .unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(lease.op_fence, receipt.op_fence);
    assert_eq!(lease.op_id, receipt.op_id);

    let request = RetireRequest {
        sandbox_id: &saved.id,
        owner: &saved.owner,
        op_id: &receipt.op_id,
        member: "fixture-successor",
        now_ms: RETIRE_AT_MS + 1,
    };
    let replay = replacement
        .seal_retirement_with_wake(&request, |sandbox, outcome| {
            assert_eq!(sandbox, &saved.id);
            assert_eq!(outcome, &RetirementOutcome::Replayed(receipt.clone()));
            wakes.fetch_add(1, Ordering::SeqCst);
        })
        .await
        .unwrap();
    assert_eq!(replay, RetirementOutcome::Replayed(receipt.clone()));
    assert_eq!(wakes.load(Ordering::SeqCst), 2);
    assert_eq!(children(&replacement, &agents, &trees).await, after);
    for original in &before.0 {
        let mut stale = original.clone();
        stale.revision += 1;
        assert_eq!(
            replacement.save_agent(original.revision, stale).await,
            Err(SandboxStoreError::Conflict)
        );
        assert!(replacement
            .claim_agent_work(
                &original.id,
                "fixture-successor",
                layer2_core::now_rfc3339(),
                super::super::work_lease_deadline(),
            )
            .await
            .unwrap()
            .is_none());
    }
    let events = replacement.sandbox_events(&saved.id, 0, 10).await.unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(
                event.kind,
                SandboxEventKind::StatusChanged {
                    to: SandboxStatus::Retiring,
                    ..
                }
            ))
            .count(),
        1
    );
    let foreign = SubjectId::new("another-owner");
    let denied = RetireRequest {
        owner: &foreign,
        ..request
    };
    assert!(matches!(
        replacement
            .seal_retirement_with_wake(&denied, |_, _| panic!("refused retirement woke"))
            .await,
        Err(SandboxStoreError::NotFound)
    ));
    assert_eq!(
        replacement
            .sandboxes
            .find_one(doc! {"_id": saved.id.as_str()})
            .await
            .unwrap(),
        Some(row)
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn standalone_agent_stop_does_not_wake_an_active_parent() {
    let (client, name) = database("active_parent_stop").await;
    let store = MongoSandboxStore::open(&client, &name).await.unwrap();
    let (parent, tree, mut agent) = claimed_agent_work_fixture(&store, "active_parent_stop").await;
    let before = store.get_sandbox(&parent.id).await.unwrap();
    let reason = AgentStopReason::Owner;
    agent.work.step = AgentWorkStep::PublishStopped;
    agent.requested_stop_reason = Some(reason.clone());
    replace_agent_fixture(&store, &agent).await;
    let expected_agent_revision = agent.revision;
    let fence = agent.work.lease.as_ref().unwrap().fence;
    let from = agent.status;
    agent
        .work
        .advance("worker", fence, AgentWorkStep::None, MINUTE.into())
        .unwrap();
    agent
        .transition(AgentStatus::Stopped, MINUTE.into(), Some(reason.clone()))
        .unwrap();
    agent.conversation.last_seq += 1;
    let mut stopped_tree = tree.clone();
    stopped_tree.transition(WorktreeStatus::Failed).unwrap();
    let stopped_event = AgentLogKind::Stopped {
        reason: reason.as_str().into(),
    };
    store
        .commit_agent_work(AgentWorkMutation {
            expected_agent_revision,
            holder: "worker".into(),
            fence,
            sandbox_event: Some(SandboxEventKind::AgentStatusChanged {
                agent_id: agent.id.clone(),
                from,
                to: AgentStatus::Stopped,
            }),
            agent: agent.clone(),
            worktree: Some(VersionedWorktree {
                expected_revision: tree.revision,
                worktree: stopped_tree,
            }),
            appended_at: MINUTE.into(),
            agent_logs: vec![stopped_event.clone()],
        })
        .await
        .unwrap();
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    assert_eq!(
        store
            .agent_log_entry(&agent.id, agent.conversation.last_seq)
            .await
            .unwrap()
            .unwrap()
            .kind,
        stopped_event
    );
    assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), before);
    assert!(store.sandbox_admitted.notified().now_or_never().is_none());
    client.database(&name).drop().await.unwrap();
}
