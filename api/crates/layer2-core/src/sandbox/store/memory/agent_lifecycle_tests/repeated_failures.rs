use super::*;
use crate::sandbox::event::AgentPreparationStage;
use crate::sandbox::store::{
    plan_agent_repeated_failure, validate_agent_repeated_failure, AgentRepeatedFailure,
    InMemorySandboxStore, SandboxStoreError,
};
use crate::sandbox::{Agent, AgentLogEntry, TypedFailure};

pub(super) fn retained_startup_failure(failure: TypedFailure) -> AgentLogKind {
    AgentLogKind::Historical {
        payload: serde_json::json!({
            "type": "work_step_failed",
            "step": AgentWorkStep::AddWorktree.operation_name(),
            "failure": failure,
        }),
        preparation_failure: Some((AgentPreparationStage::AddWorktree, failure)),
    }
}

fn seed_retained_failure(
    store: &InMemorySandboxStore,
    current: &Agent,
    class: &str,
) -> AgentLogEntry {
    let mut state = store.lock();
    let agent = state.agents.get_mut(&current.id).unwrap();
    agent.conversation.last_seq += 1;
    let marker = AgentLogEntry {
        agent_id: current.id.clone(),
        seq: agent.conversation.last_seq,
        appended_at: agent.updated_at.clone(),
        kind: retained_startup_failure(TypedFailure {
            class: class.into(),
            detail: "temporary failure".into(),
        }),
    };
    state
        .agent_logs
        .get_mut(&current.id)
        .unwrap()
        .push(marker.clone());
    marker
}

fn retained_payload(marker: &mut AgentLogEntry) -> &mut serde_json::Value {
    let AgentLogKind::Historical { payload, .. } = &mut marker.kind else {
        panic!("expected a retained failure")
    };
    payload
}

fn repeat(current: &Agent, marker: &AgentLogEntry) -> AgentRepeatedFailure {
    plan_agent_repeated_failure(
        current,
        Some(marker),
        "runtime_unavailable",
        "worker",
        current.work.lease.as_ref().unwrap().fence,
        MINUTE,
        TWO_MINUTES,
    )
    .unwrap()
    .unwrap()
}

#[tokio::test]
async fn repeated_failure_preserves_history_and_fences_every_metadata_change() {
    let store = ready_store(1).await;
    let creation = created(store.admit_agent(admission("repeat")).await.unwrap());
    // Model a retained Agent from before numbered startup custody.
    store.lock().agent_startup.remove(&creation.agent.id);
    let current = store
        .claim_agent_work(&creation.agent.id, "worker", NOW.into(), TWO_MINUTES.into())
        .await
        .unwrap()
        .unwrap();
    seed_retained_failure(&store, &current, "runtime_unavailable");
    let current = store.get_agent(&current.id).await.unwrap().unwrap();
    let marker = store
        .agent_log_entry(&current.id, current.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    let retry = repeat(&current, &marker);
    assert_eq!(
        retry.mutation.agent.conversation.last_seq,
        current.conversation.last_seq
    );
    assert_eq!(
        retry.mutation.agent.work.attempts,
        current.work.attempts + 1
    );
    assert_eq!(retry.mutation.agent.revision, current.revision + 1);
    assert!(retry.mutation.agent.work.lease.is_none());
    assert_eq!(retry.mutation.agent.work.receipts, current.work.receipts);
    assert_eq!(
        retry.mutation.agent.work.cleanup_debt,
        current.work.cleanup_debt
    );
    for variant in 0..10 {
        let mut invalid = retry.clone();
        match variant {
            0 => invalid.mutation.expected_agent_revision -= 1,
            1 => invalid.mutation.agent.revision += 1,
            2 => invalid.mutation.fence += 1,
            3 => invalid.mutation.agent.work.attempts += 1,
            4 => invalid.mutation.agent.conversation.last_seq += 1,
            5 => invalid.marker.seq -= 1,
            6 => invalid.mutation.agent_logs.push(marker.kind.clone()),
            7 => invalid.mutation.holder = "stale".into(),
            8 => {
                invalid.mutation.appended_at = TWO_MINUTES.into();
                invalid.mutation.agent.updated_at = TWO_MINUTES.into();
                invalid.mutation.agent.work.ready_at = "2026-09-05T00:03:00Z".into();
            }
            _ => {
                retained_payload(&mut invalid.marker)["failure"]["class"] = "different".into();
            }
        }
        assert_eq!(
            store
                .commit_agent_work_repeated_failure(invalid, None)
                .await,
            Err(SandboxStoreError::Conflict),
            "variant {variant}"
        );
        assert_eq!(
            store.get_agent(&current.id).await.unwrap(),
            Some(current.clone())
        );
    }
    // Deduplication requires explicit evidence from the durable tail.
    assert_eq!(
        store.commit_agent_work(retry.mutation.clone()).await,
        Err(SandboxStoreError::Conflict)
    );
    store
        .commit_agent_work_repeated_failure(retry.clone(), None)
        .await
        .unwrap();
    assert_eq!(
        store.get_agent(&current.id).await.unwrap(),
        Some(retry.mutation.agent.clone())
    );
    assert_eq!(
        store
            .agent_log_entry(&current.id, current.conversation.last_seq)
            .await
            .unwrap(),
        Some(marker.clone())
    );
    assert_eq!(
        store.commit_agent_work_repeated_failure(retry, None).await,
        Err(SandboxStoreError::Conflict)
    );

    let changed = seed_retained_failure(&store, &current, "different");
    assert_eq!(changed.seq, current.conversation.last_seq + 1);
    let latest = store.get_agent(&current.id).await.unwrap().unwrap();
    assert!(plan_agent_repeated_failure(
        &latest,
        Some(&changed),
        "runtime_unavailable",
        "worker",
        latest.work.next_fence,
        MINUTE,
        TWO_MINUTES,
    )
    .unwrap()
    .is_none());
}

#[tokio::test]
async fn repeated_failure_requires_same_stage_class_and_exact_snapshot_tail() {
    let store = ready_store(1).await;
    let creation = created(store.admit_agent(admission("repeat-marker")).await.unwrap());
    // Model a retained Agent from before numbered startup custody.
    store.lock().agent_startup.remove(&creation.agent.id);
    let current = store
        .claim_agent_work(&creation.agent.id, "worker", NOW.into(), TWO_MINUTES.into())
        .await
        .unwrap()
        .unwrap();
    seed_retained_failure(&store, &current, "runtime_unavailable");
    let current = store.get_agent(&current.id).await.unwrap().unwrap();
    let marker = store
        .agent_log_entry(&current.id, current.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    let retry = repeat(&current, &marker);
    for variant in 0..6 {
        let mut tail = marker.clone();
        match variant {
            0 => tail.agent_id = crate::AgentId("different".into()),
            1 => tail.seq -= 1,
            2 => {
                tail.kind = AgentLogKind::ConversationOpened {
                    conversation_id: "different".into(),
                    runtime_generation: 1,
                }
            }
            3 => {
                retained_payload(&mut tail)["step"] =
                    AgentWorkStep::MaterializeHome.operation_name().into()
            }
            4 => retained_payload(&mut tail)["failure"]["class"] = "different".into(),
            _ => retained_payload(&mut tail)["failure"]["detail"] = "changed detail".into(),
        }
        assert_eq!(
            validate_agent_repeated_failure(&current, &retry.mutation, &marker, Some(&tail)),
            Err(SandboxStoreError::Conflict)
        );
        if variant < 5 {
            assert!(plan_agent_repeated_failure(
                &current,
                Some(&tail),
                "runtime_unavailable",
                "worker",
                retry.mutation.fence,
                MINUTE,
                TWO_MINUTES
            )
            .unwrap()
            .is_none());
        }
    }
    assert_eq!(
        validate_agent_repeated_failure(&current, &retry.mutation, &marker, None),
        Err(SandboxStoreError::Conflict)
    );
    assert!(plan_agent_repeated_failure(
        &current,
        None,
        "runtime_unavailable",
        "worker",
        retry.mutation.fence,
        MINUTE,
        TWO_MINUTES
    )
    .unwrap()
    .is_none());
    for reserved in [
        crate::sandbox::store::AGENT_LOG_CAPACITY_FAILURE,
        crate::sandbox::store::AGENT_RUNTIME_LEDGER_HOLD,
    ] {
        let mut tail = marker.clone();
        retained_payload(&mut tail)["failure"]["class"] = reserved.into();
        assert!(plan_agent_repeated_failure(
            &current,
            Some(&tail),
            reserved,
            "worker",
            retry.mutation.fence,
            MINUTE,
            TWO_MINUTES
        )
        .unwrap()
        .is_none());
    }
}
