use super::*;
use crate::sandbox::event::AgentPreparationStage;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::store::{
    plan_agent_runtime_startup_hold_retry, SandboxStore, SandboxStoreError, WorkspaceStore,
    AGENT_RUNTIME_STARTUP_HOLD, AGENT_RUNTIME_STARTUP_HOLD_DETAIL,
};
use crate::sandbox::{AgentLogEntry, TypedFailure};
use std::time::{Duration, SystemTime};

#[tokio::test]
async fn startup_hold_at_normal_history_limit_keeps_one_marker_and_pending_work() {
    let store = ready_store(1).await;
    let now = SystemTime::now();
    let mut request = admission("startup-hold");
    request.event_at = crate::rfc3339_at(now);
    let workspace = store
        .get_workspace(&request.workspace_id)
        .await
        .unwrap()
        .unwrap();
    let mut parent = store
        .get_sandbox(&workspace.sandbox_id)
        .await
        .unwrap()
        .unwrap();
    let revision = parent.revision;
    super::super::startup_commands::bind_fixture_runtime(&mut parent);
    parent.revision += 1;
    store.save_sandbox(revision, parent).await.unwrap();
    let creation = created(store.admit_agent(request).await.unwrap());
    {
        let mut state = store.lock();
        let logs = state.agent_logs.get_mut(&creation.agent.id).unwrap();
        for seq in logs.len() as u64 + 1..=10_000 {
            logs.push(AgentLogEntry {
                agent_id: creation.agent.id.clone(),
                seq,
                appended_at: NOW.into(),
                kind: AgentLogKind::InitialPreparationFailed {
                    stage: AgentPreparationStage::AddWorktree,
                    failure: TypedFailure {
                        class: "ordinary_failure".into(),
                        detail: "temporary".into(),
                    },
                },
            });
        }
        state
            .agents
            .get_mut(&creation.agent.id)
            .unwrap()
            .conversation
            .last_seq = 10_000;
    }
    let original = store.lock().agent_logs[&creation.agent.id].clone();
    let mut claim_at = SystemTime::now();
    for attempt in 0..3 {
        let claim = claim_startup(&store, &creation.agent, "worker", claim_at)
            .await
            .unwrap_or_else(|| panic!("eligible numbered Startup operation at attempt {attempt}"));
        assert_eq!(claim.lease.op_kind, MajorOpKind::StartAgent);
        assert_eq!(claim.agent.operation_lease(), Some(&claim.lease));
        let current = claim.agent;
        let at = crate::rfc3339_at(claim_at);
        let due = crate::rfc3339_at(claim_at + Duration::from_secs(1));
        let tail = store
            .agent_log_entry(&current.id, current.conversation.last_seq)
            .await
            .unwrap();
        let mutation = plan_agent_runtime_startup_hold_retry(
            &current,
            tail.as_ref(),
            "worker",
            claim.lease.op_fence,
            &at,
            &due,
        )
        .unwrap();
        assert_eq!(mutation.agent.conversation.last_seq, 10_001);
        let mut forged = mutation.clone();
        forged.fence += 1;
        assert_eq!(
            store.commit_agent_work(forged).await,
            Err(SandboxStoreError::Conflict)
        );
        store.commit_agent_work(mutation).await.unwrap();
        let held = store.get_agent(&current.id).await.unwrap().unwrap();
        assert_eq!(held.status, AgentStatus::Starting);
        assert_eq!(held.work.ready_at, due);
        assert_eq!(held.work.cleanup_debt, creation.agent.work.cleanup_debt);
        assert_eq!(held.work.original_open, creation.agent.work.original_open);
        assert!(held.failure.is_none());
        let logs = &store.lock().agent_logs[&held.id];
        assert_eq!(logs.len(), 10_001);
        assert_eq!(&logs[..10_000], original.as_slice());
        assert_eq!(
            logs[10_000].kind,
            AgentLogKind::LifecycleCapacityExhausted {
                failure: TypedFailure {
                    class: AGENT_RUNTIME_STARTUP_HOLD.into(),
                    detail: AGENT_RUNTIME_STARTUP_HOLD_DETAIL.into(),
                },
            }
        );
        claim_at += ActiveOpLease::LEASE_DURATION + Duration::from_secs(1);
    }
}
