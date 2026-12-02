use super::*;
use crate::sandbox::store::{
    plan_agent_cleanup_capacity_retry, AgentControlStore, AgentControlTarget, AgentStopRequest,
    SandboxStoreError,
};
use crate::sandbox::AgentStopReason;

#[tokio::test]
async fn cleanup_capacity_retry_requires_retained_evidence_in_memory_snapshot() {
    let store = lifecycle_store(1).await;
    let creation = created(
        store
            .admit_agent(admission("capacity-retry"))
            .await
            .unwrap(),
    );
    store
        .schedule_agent_stop(AgentStopRequest {
            target: AgentControlTarget::from(&creation.agent),
            reason: AgentStopReason::Owner,
            requested_at: NOW.into(),
        })
        .await
        .unwrap();
    let current = store
        .claim_agent_work(&creation.agent.id, "worker", NOW.into(), MINUTE.into())
        .await
        .unwrap()
        .unwrap();
    let fence = current.operation_lease().unwrap().op_fence;
    let original = store.agent_log(&current.id, 0, 200).await.unwrap();
    let tail = original.last().cloned().unwrap();
    assert_eq!(
        plan_agent_cleanup_capacity_retry(&current, None, "worker", fence, NOW, MINUTE)
            .unwrap_err(),
        SandboxStoreError::SequenceConflict
    );
    let first =
        plan_agent_cleanup_capacity_retry(&current, Some(&tail), "worker", fence, NOW, MINUTE)
            .unwrap();
    assert!(first.agent_logs.is_empty());
    assert_eq!(
        first.agent.conversation.last_seq,
        current.conversation.last_seq
    );
    assert_eq!(first.agent.work.attempts, current.work.attempts + 1);
    let mut wrong_fence = first.clone();
    wrong_fence.fence += 1;
    assert_eq!(
        store.commit_agent_work(wrong_fence).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&current.id).await.unwrap(),
        Some(current.clone())
    );
    store.commit_agent_work(first).await.unwrap();
    let current = store
        .claim_agent_work(&current.id, "worker", MINUTE.into(), TWO_MINUTES.into())
        .await
        .unwrap()
        .unwrap();
    let fence = current.operation_lease().unwrap().op_fence;
    assert!(fence > 1);
    let last = store
        .agent_log_entry(&current.id, current.conversation.last_seq)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(last, tail);
    assert_eq!(
        plan_agent_cleanup_capacity_retry(&current, None, "worker", fence, MINUTE, TWO_MINUTES)
            .unwrap_err(),
        SandboxStoreError::SequenceConflict
    );
    let retry = plan_agent_cleanup_capacity_retry(
        &current,
        Some(&last),
        "worker",
        fence,
        MINUTE,
        TWO_MINUTES,
    )
    .unwrap();
    assert!(retry.agent_logs.is_empty());
    let mut expired = retry.clone();
    expired.appended_at = TWO_MINUTES.into();
    expired.agent.updated_at = TWO_MINUTES.into();
    expired.agent.work.ready_at = "2026-09-05T00:03:00Z".into();
    assert_eq!(
        store.commit_agent_work(expired).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(
        store.get_agent(&current.id).await.unwrap(),
        Some(current.clone())
    );
    store.commit_agent_work(retry.clone()).await.unwrap();
    assert_eq!(
        store.get_agent(&current.id).await.unwrap(),
        Some(retry.agent)
    );
    let retained = store.agent_log(&current.id, 0, 200).await.unwrap();
    assert_eq!(retained, original);
}
