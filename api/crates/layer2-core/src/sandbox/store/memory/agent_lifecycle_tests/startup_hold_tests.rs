use super::*;
use crate::sandbox::event::AgentPreparationStage;
use crate::sandbox::store::{
    plan_agent_runtime_startup_hold_retry, SandboxStoreError, AGENT_RUNTIME_STARTUP_HOLD,
    AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
};
use crate::sandbox::{AgentLogEntry, TypedFailure};
use std::time::{Duration, SystemTime};

#[tokio::test]
async fn startup_hold_at_normal_history_limit_keeps_one_marker_and_pending_work() {
    let store = lifecycle_store(1).await;
    let now = SystemTime::now();
    let mut request = admission("startup-hold");
    request.event_at = crate::rfc3339_at(now);
    let creation = created(store.admit_agent(request).await.unwrap());
    let marker = AgentLogKind::LifecycleCapacityExhausted {
        failure: TypedFailure {
            class: AGENT_RUNTIME_STARTUP_HOLD.into(),
            detail: AGENT_RUNTIME_STARTUP_HOLD_DETAIL.into(),
        },
    };
    {
        let mut state = store.lock();
        let logs = state.domain.agent_logs.get_mut(&creation.agent.id).unwrap();
        for seq in logs.len() as u64 + 1..10_000 {
            logs.push(AgentLogEntry {
                agent_id: creation.agent.id.clone(),
                seq,
                appended_at: crate::rfc3339_at(now),
                kind: AgentLogKind::InitialPreparationFailed {
                    stage: AgentPreparationStage::AddWorktree,
                    failure: TypedFailure {
                        class: "ordinary_failure".into(),
                        detail: "temporary".into(),
                    },
                },
            });
        }
        logs.push(AgentLogEntry {
            agent_id: creation.agent.id.clone(),
            seq: 10_000,
            appended_at: crate::rfc3339_at(now),
            kind: marker.clone(),
        });
        state
            .domain
            .agents
            .get_mut(&creation.agent.id)
            .unwrap()
            .conversation
            .last_seq = 10_000;
    }
    let original = store.lock().domain.agent_logs[&creation.agent.id].clone();
    let start = SystemTime::now() + Duration::from_secs(1);
    for step in 0_u64..3 {
        let at = start + Duration::from_secs(step * 6);
        let due = at + Duration::from_secs(6);
        let at_str = crate::rfc3339_at(at);
        let due_str = crate::rfc3339_at(due);
        let claim = claim_startup(&store, &creation.agent, "worker", at)
            .await
            .unwrap();
        let tail = store
            .agent_log_entry(&claim.agent.id, claim.agent.conversation.last_seq)
            .await
            .unwrap();
        let mutation = plan_agent_runtime_startup_hold_retry(
            &claim.agent,
            tail.as_ref(),
            "worker",
            claim.lease.op_fence,
            &at_str,
            &due_str,
        )
        .unwrap();
        assert_eq!(mutation.agent.conversation.last_seq, 10_000);
        assert!(mutation.agent_logs.is_empty());
        let mut forged = mutation.clone();
        forged.fence += 1;
        assert_eq!(
            store.commit_agent_work(forged).await,
            Err(SandboxStoreError::Conflict)
        );
        store.commit_agent_work(mutation).await.unwrap();
        let held = store.get_agent(&claim.agent.id).await.unwrap().unwrap();
        assert_eq!(held.status, AgentStatus::Starting);
        assert_eq!(held.work.ready_at, due_str);
        assert_eq!(held.work.attempts, u32::try_from(step + 1).unwrap());
        assert_eq!(held.work.cleanup_debt, creation.agent.work.cleanup_debt);
        assert_eq!(held.work.original_open, creation.agent.work.original_open);
        assert!(held.failure.is_none());
        let logs = &store.lock().domain.agent_logs[&held.id];
        assert_eq!(logs.len(), 10_000);
        assert_eq!(logs.as_slice(), original.as_slice());
        assert_eq!(logs[9_999].kind, marker);
    }
}
