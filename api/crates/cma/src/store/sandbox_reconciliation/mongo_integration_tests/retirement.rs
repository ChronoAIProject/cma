//! Retirement seals child state and keeps terminal history in both log formats.
use super::*;
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication, RetirementReceipt,
};
use layer2_core::sandbox::{
    AgentLogEntry, FirstMessageDelivery, FirstMessageRecord, QueuedAgentMessage,
};
use mongodb::bson::DateTime;
use std::time::Duration;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_case6_requires_exact_native_finality_across_two_coordinators() {
    crate::sandbox::exercise_native_retirement_finality().await;
}

pub(super) async fn seed(store: &MongoSandboxStore, segmented: bool) -> (Sandbox, Vec<Agent>) {
    let member = store.seed_native_retirement_fixture("sbx_retirement").await;
    let parent = store
        .get_sandbox(&member.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let children = retirement_children(store, &parent, segmented).await;
    (parent, children)
}

pub(super) fn request(parent: &Sandbox) -> RetireRequest<'_> {
    RetireRequest {
        sandbox_id: &parent.id,
        owner: &parent.owner,
        op_id: "fixture-retirement",
        member: "fixture-manager",
        now_ms: DateTime::now().timestamp_millis(),
    }
}

pub(super) fn target(receipt: &RetirementReceipt) -> RetireTarget<'_> {
    RetireTarget {
        sandbox_id: &receipt.sandbox_id,
        owner: &receipt.owner,
        op_id: &receipt.op_id,
        write_fence: receipt.op_fence,
    }
}

async fn retirement_children(
    store: &MongoSandboxStore,
    sandbox: &Sandbox,
    segmented: bool,
) -> Vec<Agent> {
    let mut working = ready_agent(sandbox, "agt_working");
    working.status = AgentStatus::Working;
    working.conversation.active_turn = Some(5);
    working.conversation.last_seq = 5;
    working.conversation.operation = Some(
        AgentOperationRecord::new(
            1,
            1,
            5,
            AgentOperationIntent::send_message("interrupted owner work"),
            BEFORE.into(),
        )
        .unwrap(),
    );
    working.conversation.queued_messages =
        vec![QueuedAgentMessage::new(4, "queued work".into(), BEFORE.into()).unwrap()];
    store
        .agents
        .insert_one(crate::store::agents::agent_document(&working).unwrap())
        .await
        .unwrap();
    for (i, kind) in [
        AgentLogKind::Created {
            workspace_id: working.workspace_id.clone(),
            worktree_id: working.worktree_id.clone(),
        },
        AgentLogKind::ConversationOpened {
            conversation_id: working.conversation.conversation_id.clone().unwrap(),
            runtime_generation: 1,
        },
        AgentLogKind::OwnerMessage {
            content: "interrupted owner work".into(),
        },
        AgentLogKind::OwnerMessage {
            content: "queued work".into(),
        },
        AgentLogKind::TurnStarted {
            turn_sequence: 5,
            origin_key: Some("queued-message:3".into()),
            model: None,
        },
    ]
    .into_iter()
    .enumerate()
    {
        store
            .agent_log
            .insert_one(
                crate::store::agent_log::log_document(&AgentLogEntry {
                    agent_id: working.id.clone(),
                    seq: i as u64 + 1,
                    appended_at: BEFORE.into(),
                    kind,
                })
                .unwrap(),
            )
            .await
            .unwrap();
    }
    let worktree = layer2_core::sandbox::Worktree {
        id: working.worktree_id.clone(),
        workspace_id: working.workspace_id.clone(),
        sandbox_id: sandbox.id.clone(),
        owner: sandbox.owner.clone(),
        name: "wt-1".into(),
        path: "/home/cma/project/.worktrees/wt-1".into(),
        branch: "cma/wt-1".into(),
        base_commit: "synthetic-original".into(),
        status: layer2_core::sandbox::WorktreeStatus::Ready,
        agent_id: Some(working.id.clone()),
        revision: 1,
    };
    store
        .worktrees
        .insert_one(crate::store::worktrees::worktree_document(&worktree).unwrap())
        .await
        .unwrap();
    if segmented {
        let db = store.client.database(&store.agents.namespace().db);
        crate::store::agent_log_segments::schema::migrate(&db)
            .await
            .unwrap();
        crate::store::migrations::agent_log_source_keys::prepare_for_test(&db).await;
        working = scoped::admit(store, &working, 0).await;
    }
    let mut children = vec![working];
    for (id, status) in [
        ("agt_ready", AgentStatus::Ready),
        ("agt_starting", AgentStatus::Starting),
        ("agt_paused", AgentStatus::Paused),
        ("agt_terminal", AgentStatus::Stopped),
    ] {
        let mut child = ready_agent(sandbox, id);
        child.status = status;
        if status == AgentStatus::Starting {
            child.ready_at = None;
            child.conversation.conversation_id = None;
            child.conversation.runtime_generation = None;
            child.conversation.first_message =
                Some(FirstMessageRecord::new("launch", "first work", BEFORE).unwrap());
        }
        if status == AgentStatus::Stopped {
            child.stop_reason = Some(AgentStopReason::Owner);
            child.stopped_at = Some(BEFORE.into());
        }
        if status == AgentStatus::Starting {
            store
                .agents
                .insert_one(crate::store::agents::agent_document(&child).unwrap())
                .await
                .unwrap();
            store
                .agent_log
                .insert_one(
                    crate::store::agent_log::log_document(&AgentLogEntry {
                        agent_id: child.id.clone(),
                        seq: 1,
                        appended_at: BEFORE.into(),
                        kind: AgentLogKind::Created {
                            workspace_id: child.workspace_id.clone(),
                            worktree_id: child.worktree_id.clone(),
                        },
                    })
                    .unwrap(),
                )
                .await
                .unwrap();
        } else {
            insert_agent(store, &child, BEFORE).await;
        }
        children.push(child);
    }
    children
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_finality_is_atomic_truthful_and_rejects_delayed_close_publication() {
    for segmented in [false, true] {
        let (client, name, store) = database().await;
        let (parent, children) = seed(&store, segmented).await;
        let working = &children[0];
        let history = store.agent_log(&working.id, 0, 100).await.unwrap();
        let request = request(&parent);
        let left = store.seal_retirement_with_wake(&request, |_, _| {});
        let right = store.seal_retirement_with_wake(&request, |_, _| {});
        let (left, right) = tokio::join!(left, right);
        let (left, right) = (left.unwrap(), right.unwrap());
        assert_eq!(left.receipt(), right.receipt());
        assert!(matches!(
            (&left, &right),
            (RetirementOutcome::Sealed(_), RetirementOutcome::Replayed(_))
                | (RetirementOutcome::Replayed(_), RetirementOutcome::Sealed(_))
        ));

        let settled = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(settled.status, SandboxStatus::Retiring);
        assert_eq!(settled.runtime, parent.runtime);
        assert_eq!(settled.lifecycle.home, parent.lifecycle.home);
        assert_eq!(settled.lifecycle.checkpoints, parent.lifecycle.checkpoints);
        assert_eq!(settled.credential, parent.credential);
        for child in &children {
            let after = store.get_agent(&child.id).await.unwrap().unwrap();
            assert_eq!(after.status, AgentStatus::Deleted);
            assert_eq!(after.revision, child.revision + 1);
            assert_eq!(
                after.conversation.conversation_id,
                child.conversation.conversation_id
            );
            assert_eq!(
                after.conversation.runtime_generation,
                child.conversation.runtime_generation
            );
        }
        let after = store.get_agent(&working.id).await.unwrap().unwrap();
        assert_eq!(
            after.conversation.operation.unwrap().state,
            AgentOperationDelivery::RuntimeLost
        );
        assert!(after.conversation.active_turn.is_none());
        assert!(after.conversation.queued_messages.is_empty());
        assert_eq!(
            store
                .get_agent(&children[2].id)
                .await
                .unwrap()
                .unwrap()
                .conversation
                .first_message
                .unwrap()
                .state,
            FirstMessageDelivery::Failed
        );
        let logs = store.agent_log(&working.id, 0, 100).await.unwrap();
        assert_eq!(&logs[..history.len()], history);
        assert_eq!(
            logs.iter()
                .filter(|entry| entry.kind == AgentLogKind::TurnInterrupted { turn_sequence: 5 })
                .count(),
            1
        );
        assert_eq!(
            logs.iter()
                .filter(|entry| entry.kind == AgentLogKind::Deleted)
                .count(),
            1
        );
        assert!(!logs
            .iter()
            .any(|entry| matches!(entry.kind, AgentLogKind::TurnCompleted { .. })));
        let mut delayed = working.clone();
        delayed.revision += 1;
        delayed.updated_at = OBSERVED.into();
        assert_eq!(
            store.save_agent(working.revision, delayed).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(store.agent_log(&working.id, 0, 100).await.unwrap(), logs);
        client.database(&name).drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retirement_finality_refuses_new_child_stale_parent_and_external_debt() {
    use super::retirement_commit::settle_original_home;

    for segmented in [false, true] {
        let (client, name, store) = database().await;
        let (parent, children) = seed(&store, segmented).await;
        let request = request(&parent);
        let now = request.now_ms;
        let outcome = store
            .seal_retirement_with_wake(&request, |_, _| {})
            .await
            .unwrap();
        let target = target(outcome.receipt());
        let sealed = store.get_sandbox(&parent.id).await.unwrap().unwrap();
        assert_eq!(sealed.status, SandboxStatus::Retiring);
        let sealed_events = store.sandbox_events(&parent.id, 0, 100).await.unwrap();

        let mut new_child = ready_agent(&parent, "agt_after_retirement_seal");
        new_child.conversation.last_seq = 0;
        assert_eq!(
            store.create_agent(new_child.clone()).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(store.get_agent(&new_child.id).await.unwrap(), None);
        let mut stale_child = children[1].clone();
        stale_child.revision += 1;
        stale_child.updated_at = OBSERVED.into();
        assert_eq!(
            store.save_agent(children[1].revision, stale_child).await,
            Err(SandboxStoreError::Conflict)
        );

        let stale = RetireTarget {
            write_fence: target.write_fence + 1,
            ..target
        };
        let retention = Duration::from_secs(60);
        assert_eq!(
            store
                .publish_retirement(&stale, now, retention)
                .await
                .unwrap(),
            RetirementPublication::StaleFence
        );
        let other_operation = RetireTarget {
            op_id: "unrelated-retirement",
            ..target
        };
        assert_eq!(
            store
                .publish_retirement(&other_operation, now, retention)
                .await
                .unwrap(),
            RetirementPublication::Superseded
        );
        assert_eq!(
            store
                .publish_retirement(&target, now, retention)
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        assert_eq!(store.get_sandbox(&parent.id).await.unwrap(), Some(sealed));
        assert_eq!(
            store.sandbox_events(&parent.id, 0, 100).await.unwrap(),
            sealed_events
        );

        settle_original_home(&store, &parent, now).await;
        assert!(matches!(
            store
                .publish_retirement(&target, now, retention)
                .await
                .unwrap(),
            RetirementPublication::Retired { .. }
        ));
        assert_eq!(
            store
                .get_agent(&children[1].id)
                .await
                .unwrap()
                .unwrap()
                .status,
            AgentStatus::Deleted
        );
        client.database(&name).drop().await.unwrap();
    }
}
