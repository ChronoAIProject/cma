use super::*;
use crate::sandbox::worker::AGENTS_STOPPING_DETAIL;
use crate::store::sandbox_mongo_integration_tests::work_lease_deadline;
use futures_util::FutureExt as _;
use layer2_core::sandbox::store::SandboxTransactionOutcome;
use layer2_core::sandbox::work_retry::WorkRetryFailure;

const RETRY_AT: &str = "2026-09-05T00:05:00Z";
const PARKED: &str = "9999-12-31T23:59:59Z";

async fn retiring(store: &MongoSandboxStore, parent: Sandbox, due: &str) -> Sandbox {
    retiring_with_attempts(store, parent, due, 0).await
}

async fn retiring_with_attempts(
    store: &MongoSandboxStore,
    mut parent: Sandbox,
    due: &str,
    attempts: u32,
) -> Sandbox {
    let previous_status = parent.status;
    let previous_revision = parent.revision;
    parent.begin_retirement(NOW.into()).unwrap();
    parent.work.ready_at = due.into();
    parent.work.attempts = attempts;
    store
        .commit(SandboxTransaction::SaveSandboxAndAppend {
            command_revival: None,
            released_runtime: None,
            expected_revision: previous_revision,
            sandbox: Box::new(parent.clone()),
            event_at: NOW.into(),
            event: SandboxEventKind::StatusChanged {
                from: previous_status,
                to: SandboxStatus::Retiring,
            },
        })
        .await
        .unwrap();
    parent
}

async fn publish_stop(store: &MongoSandboxStore, mut worktree: Worktree, mut agent: Agent) {
    let reason = AgentStopReason::SandboxRetired;
    agent.work.step = AgentWorkStep::PublishStopped;
    agent.requested_stop_reason = Some(reason.clone());
    replace_agent_fixture(store, &agent).await;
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
    let expected_worktree_revision = worktree.revision;
    worktree.transition(WorktreeStatus::Failed).unwrap();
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
            agent,
            worktree: Some(VersionedWorktree {
                expected_revision: expected_worktree_revision,
                worktree,
            }),
            appended_at: MINUTE.into(),
            agent_logs: vec![AgentLogKind::Stopped {
                reason: reason.as_str().into(),
            }],
        })
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_stop_wake_only_makes_the_last_live_agents_parent_due() {
    let (client, name) = database("last_agent_stop_wake").await;
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.retirement_stop_wake_enabled = true;
    let (parent, worktree, agent) = claimed_agent_work_fixture(&store, "last_stop").await;
    let mut sibling = agent.clone();
    let mut sibling_worktree = worktree.clone();
    sibling.id = AgentId("agt_last_stop_sibling".into());
    sibling.revision = 1;
    sibling.creation_key = "last-stop-sibling".into();
    sibling_worktree.id = WorktreeId("wkt_last_stop_sibling".into());
    sibling_worktree.agent_id = Some(sibling.id.clone());
    sibling_worktree.name = "last-stop-sibling".into();
    sibling_worktree.path = "/home/cma/project/.worktrees/last-stop-sibling".into();
    sibling.worktree_id = sibling_worktree.id.clone();
    store
        .create_worktree(sibling_worktree.clone())
        .await
        .unwrap();
    store.create_agent(sibling.clone()).await.unwrap();
    let parent = retiring(&store, parent, RETRY_AT).await;

    publish_stop(&store, sibling_worktree, sibling).await;
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap(),
        Some(parent.clone())
    );
    assert!(store.sandbox_admitted.notified().now_or_never().is_none());
    publish_stop(&store, worktree, agent).await;
    let mut woken = parent.clone();
    woken.revision += 1;
    woken.work.ready_at = MINUTE.into();
    let reopened = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(reopened.get_sandbox(&parent.id).await.unwrap(), Some(woken));
    assert_eq!(
        reopened.due_sandbox_work(MINUTE, 10).await.unwrap(),
        vec![parent.id]
    );
    assert!(store.sandbox_admitted.notified().now_or_never().is_some());

    let (parent, worktree, agent) = claimed_agent_work_fixture(&store, "parked_stop").await;
    let parked = retiring(&store, parent, PARKED).await;
    publish_stop(&store, worktree, agent).await;
    assert_eq!(store.get_sandbox(&parked.id).await.unwrap(), Some(parked));
    assert!(store.sandbox_admitted.notified().now_or_never().is_none());
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_stop_wake_survives_a_concurrent_stop_agents_lease() {
    exercise_in_flight_stop(false, AGENTS_STOPPING_DETAIL, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_stop_wake_survives_the_last_child_waiting_attempt() {
    exercise_in_flight_stop(true, AGENTS_STOPPING_DETAIL, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn retirement_stop_wake_does_not_override_exhausted_runtime_failure() {
    exercise_in_flight_stop(true, "runtime dependency unavailable", false).await;
}

async fn exercise_in_flight_stop(exhausted: bool, detail: &str, expect_wake: bool) {
    let (client, name) = database("leased_agent_stop_wake").await;
    let mut store = MongoSandboxStore::open(&client, &name).await.unwrap();
    store.retirement_stop_wake_enabled = true;
    let (parent, worktree, agent) = claimed_agent_work_fixture(&store, "leased_stop").await;
    let attempts = if exhausted {
        WorkRetryFailure::Waiting.retry_budget()
    } else {
        0
    };
    let retiring = retiring_with_attempts(&store, parent, NOW, attempts).await;
    let claimed = store
        .claim_sandbox_work(&retiring.id, "retire", NOW.into(), work_lease_deadline())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        store.sandbox_admitted.notified().now_or_never().is_some(),
        !exhausted
    );

    publish_stop(&store, worktree, agent).await;
    assert_eq!(
        store.get_sandbox(&retiring.id).await.unwrap(),
        Some(claimed.clone())
    );
    assert!(store.due_sandbox_work(MINUTE, 10).await.unwrap().is_empty());
    assert!(store.sandbox_admitted.notified().now_or_never().is_none());

    let mut proposal = claimed.clone();
    let fence = claimed.work.lease.as_ref().unwrap().fence;
    if exhausted {
        proposal.work.stop_retirement("retire", fence).unwrap();
    } else {
        proposal
            .work
            .retry("retire", fence, RETRY_AT.into())
            .unwrap();
    }
    proposal.revision += 1;
    proposal.updated_at = MINUTE.into();
    let outcome = store
        .commit_with_outcome(SandboxTransaction::SaveSandboxAndAppend {
            command_revival: None,
            released_runtime: None,
            expected_revision: claimed.revision,
            sandbox: Box::new(proposal.clone()),
            event_at: MINUTE.into(),
            event: SandboxEventKind::WorkStepFailed {
                step: SandboxWorkStep::StopAgents,
                failure: TypedFailure {
                    class: "retryable_transient".into(),
                    detail: detail.into(),
                },
            },
        })
        .await
        .unwrap();
    assert_eq!(
        outcome,
        if expect_wake {
            SandboxTransactionOutcome::RetirementMadeDue
        } else {
            SandboxTransactionOutcome::Applied
        }
    );
    if expect_wake {
        proposal.work.ready_at = MINUTE.into();
    }
    let replacement = MongoSandboxStore::open(&client, &name).await.unwrap();
    assert_eq!(
        replacement.get_sandbox(&retiring.id).await.unwrap(),
        Some(proposal)
    );
    assert_eq!(
        replacement.due_sandbox_work(MINUTE, 10).await.unwrap(),
        if expect_wake {
            vec![retiring.id]
        } else {
            Vec::new()
        }
    );
    assert_eq!(
        store.sandbox_admitted.notified().now_or_never().is_some(),
        expect_wake
    );
    client.database(&name).drop().await.unwrap();
}
