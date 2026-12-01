use super::*;
use crate::sandbox::event::AgentPreparationStage;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::store::{AgentWorkMutation, InMemorySandboxStore, SandboxStoreError};
use crate::sandbox::{Agent, AgentLogEntry, TypedFailure};

fn retained_failure(
    store: &InMemorySandboxStore,
    mut agent: Agent,
) -> (Agent, ActiveOpLease, AgentLogEntry) {
    let admitted_at = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    let lease = ActiveOpLease::successor(
        None,
        "startup-operation".into(),
        MajorOpKind::StartAgent,
        "worker".into(),
        admitted_at,
    )
    .unwrap();
    agent.hydrate_operation_lease(Some(lease.clone()));
    agent.conversation.last_seq += 1;
    let marker = AgentLogEntry {
        agent_id: agent.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: NOW.into(),
        kind: AgentLogKind::InitialPreparationFailed {
            stage: AgentPreparationStage::OpenConversation,
            failure: TypedFailure {
                class: "runtime_unavailable".into(),
                detail: "temporary failure".into(),
            },
        },
    };
    let mut state = store.lock();
    state
        .agent_logs
        .get_mut(&agent.id)
        .unwrap()
        .push(marker.clone());
    state.agents.insert(agent.id.clone(), agent.clone());
    (agent, lease, marker)
}

#[tokio::test]
async fn repeated_failure_preserves_history_and_fences_every_metadata_change() {
    let store = ready_store(1).await;
    let creation = created(store.admit_agent(admission("repeat")).await.unwrap());
    let (current, lease, marker) = retained_failure(&store, creation.agent);
    let retry = AgentWorkMutation::plan_scoped_retry(
        &current,
        &lease,
        Some(&marker),
        Some(&marker),
        NOW,
        MINUTE,
    )
    .unwrap();
    assert_eq!(retry.agent.conversation, current.conversation);
    assert_eq!(retry.agent.work.attempts, current.work.attempts + 1);
    assert_eq!(retry.agent.revision, current.revision + 1);
    assert_eq!(retry.agent.operation_lease(), Some(&lease));
    assert_eq!(retry.agent.work.original_open, current.work.original_open);
    assert_eq!(retry.agent.work.cleanup_debt, current.work.cleanup_debt);

    for field in [
        "predecessor",
        "revision",
        "fence",
        "attempts",
        "sequence",
        "append",
        "holder",
        "expired",
        "event",
    ] {
        let mut forged = retry.clone();
        match field {
            "predecessor" => forged.expected_agent_revision -= 1,
            "revision" => forged.agent.revision += 1,
            "fence" => forged.fence += 1,
            "attempts" => forged.agent.work.attempts += 1,
            "sequence" => forged.agent.conversation.last_seq += 1,
            "append" => forged.agent_logs.push(marker.kind.clone()),
            "holder" => forged.holder = "stale".into(),
            "expired" => forged.appended_at = MINUTE.into(),
            "event" => {
                forged.sandbox_event = Some(SandboxEventKind::AgentDeleted {
                    agent_id: current.id.clone(),
                })
            }
            _ => unreachable!(),
        }
        assert_eq!(
            store.commit_agent_scoped_retry(forged, &lease, Some(&marker)),
            Err(SandboxStoreError::Conflict),
            "{field}",
        );
        assert_eq!(
            store.get_agent(&current.id).await.unwrap(),
            Some(current.clone())
        );
    }
    store
        .commit_agent_scoped_retry(retry.clone(), &lease, Some(&marker))
        .unwrap();
    assert_eq!(
        store.get_agent(&current.id).await.unwrap(),
        Some(retry.agent.clone())
    );
    assert_eq!(
        store
            .agent_log_entry(&current.id, current.conversation.last_seq)
            .await
            .unwrap(),
        Some(marker.clone())
    );
    assert_eq!(
        store.commit_agent_scoped_retry(retry, &lease, Some(&marker)),
        Err(SandboxStoreError::Conflict)
    );
}

#[tokio::test]
async fn repeated_failure_requires_the_same_stage_class_and_persisted_tail() {
    let store = ready_store(1).await;
    let creation = created(store.admit_agent(admission("repeat-marker")).await.unwrap());
    let (current, lease, marker) = retained_failure(&store, creation.agent);
    let retry = AgentWorkMutation::plan_scoped_retry(
        &current,
        &lease,
        Some(&marker),
        Some(&marker),
        NOW,
        MINUTE,
    )
    .unwrap();
    for field in [
        "agent", "sequence", "time", "kind", "stage", "class", "detail",
    ] {
        let mut wrong = marker.clone();
        let AgentLogKind::InitialPreparationFailed { stage, failure } = &mut wrong.kind else {
            unreachable!();
        };
        match field {
            "agent" => wrong.agent_id = crate::AgentId("agt_other".into()),
            "sequence" => wrong.seq -= 1,
            "time" => wrong.appended_at = MINUTE.into(),
            "kind" => wrong.kind = AgentLogKind::Deleted,
            "stage" => *stage = AgentPreparationStage::MaterializeHome,
            "class" => failure.class = "different_failure".into(),
            "detail" => failure.detail.push('!'),
            _ => unreachable!(),
        }
        assert_eq!(
            store.commit_agent_scoped_retry(retry.clone(), &lease, Some(&wrong)),
            Err(SandboxStoreError::SequenceConflict),
            "{field}",
        );
    }
    let mut stale = lease.clone();
    stale.op_fence += 1;
    assert_eq!(
        store.commit_agent_scoped_retry(retry, &stale, Some(&marker)),
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(store.get_agent(&current.id).await.unwrap(), Some(current));
}
