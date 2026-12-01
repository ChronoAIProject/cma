use super::certification::automatic;
use super::*;
use crate::store::agent_failure_pacing::{ConnectionRetryAdmission, ConnectionRetryRefusal};
use layer2_core::sandbox::store::{AgentConnectionRecoveryCandidate, WorktreeStore};
use layer2_core::sandbox::{InactivityPauseRefusal, Worktree, WorktreeStatus};
use std::time::{Duration, SystemTime};

const RECOVERY_AT: &str = "2026-09-05T00:27:00Z";
const REPEATED_AT: &str = "2026-09-05T00:28:00Z";

pub(super) fn retained_connection_publication() -> AgentLogKind {
    AgentLogKind::Historical {
        payload: serde_json::json!({"type": "work_step_completed", "step": "publish_connection"}),
        preparation_failure: None,
    }
}

async fn retry_retained_attachment(store: &MongoSandboxStore, agent: &Agent, at: &str) {
    let candidate = AgentConnectionRecoveryCandidate::from_agent(agent).unwrap();
    let time = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(at).unwrap());
    let ConnectionRetryAdmission::Due(observed) = store
        .admit_connection_retry(&candidate, time)
        .await
        .unwrap()
    else {
        panic!("the retained attachment should be due for observation");
    };
    assert!(observed.parents_ready);
    let delay = Duration::from_secs(5);
    assert!(store
        .record_connection_retry(
            &observed,
            ConnectionRetryRefusal::RuntimeUnavailable,
            time,
            delay
        )
        .await
        .unwrap());
    assert!(matches!(
        store
            .admit_connection_retry(&candidate, time)
            .await
            .unwrap(),
        ConnectionRetryAdmission::Held
    ));
    let ConnectionRetryAdmission::Due(expired) = store
        .admit_connection_retry(&candidate, time + delay)
        .await
        .unwrap()
    else {
        panic!("the retained attachment retry should be due again");
    };
    assert!(store.clear_connection_retry(&expired).await.unwrap());
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn quiet_connection_recovery_keeps_the_material_clock_and_exact_log_head() {
    let f = TestStore::open().await;
    for (id, rows, recent_work) in [
        ("sbx_quiet_recovery", 3, false),
        ("sbx_certified_recovery", 257, false),
        ("sbx_recent_work_recovery", 3, true),
    ] {
        let sandbox = active_sandbox(id);
        f.store.create_sandbox(sandbox.clone()).await.unwrap();
        let mut agent = ready_agent(&sandbox, &format!("agt_{id}"));
        agent.conversation.last_seq = rows;
        let mut history = small_history(&agent, rows);
        if recent_work {
            history.last_mut().unwrap().appended_at = RECOVERY_AT.into();
        }
        // Existing connection bookkeeping remains readable after the cutover.
        for at in [RECOVERY_AT, REPEATED_AT] {
            agent.conversation.last_seq += 1;
            let mut entry = log(
                &agent,
                agent.conversation.last_seq,
                retained_connection_publication(),
            );
            entry.appended_at = at.into();
            history.push(entry);
        }
        seed_legacy(&f.store, &agent, &history).await;
        // The predecessor writer persisted the material clock with its last
        // audit completion. Preserve that evidence in the retained fixture.
        let proof = doc! {
            "conversation_id": agent.conversation.conversation_id.as_deref().unwrap(),
            "generation": i64::try_from(agent.conversation.runtime_generation.unwrap()).unwrap(),
            "seq": i64::try_from(agent.conversation.last_seq).unwrap(),
            "appended_at": REPEATED_AT,
            "activity_at": if recent_work { RECOVERY_AT } else { IDLE_AT },
        };
        let written = f
            .store
            .agents
            .update_one(
                doc! {"_id": agent.id.as_str()},
                doc! {"$set": {"quiet_connection_recovery_activity_v1": proof}},
            )
            .await
            .unwrap();
        assert_eq!(written.matched_count, 1);
        let workspace = super::super::runtime_update_integration_tests::workspace(&sandbox);
        f.store.create_workspace(workspace).await.unwrap();
        f.store
            .create_worktree(Worktree {
                id: agent.worktree_id.clone(),
                workspace_id: agent.workspace_id.clone(),
                sandbox_id: agent.sandbox_id.clone(),
                owner: agent.owner.clone(),
                name: "wt-1".into(),
                path: "/home/cma/update/.worktrees/wt-1".into(),
                branch: "cma/wt-1".into(),
                base_commit: "a".repeat(40),
                status: WorktreeStatus::Ready,
                agent_id: Some(agent.id.clone()),
                revision: 1,
            })
            .await
            .unwrap();

        retry_retained_attachment(&f.store, &agent, RECOVERY_AT).await;
        retry_retained_attachment(&f.store, &agent, REPEATED_AT).await;
        assert_eq!(
            f.store.agent_log(&agent.id, rows, 3).await.unwrap(),
            &history[usize::try_from(rows).unwrap()..]
        );
        let request = f.request(&sandbox);
        if rows > MAX_LEGACY_ROWS as u64 {
            for _ in 0..3 {
                assert_eq!(
                    automatic(&f, &sandbox).await,
                    SandboxMaintenanceOutcome::NotEligible
                );
            }
        }
        let preview = f
            .store
            .preview_inactivity_pause_with_reason(request.clone())
            .await
            .unwrap();
        assert_eq!(
            preview.refusal,
            recent_work.then_some(InactivityPauseRefusal::RecentAgentActivity)
        );
        assert_unchanged(&f.store, &sandbox).await;
        assert_eq!(
            automatic(&f, &sandbox).await,
            if recent_work {
                SandboxMaintenanceOutcome::NotEligible
            } else {
                SandboxMaintenanceOutcome::Scheduled
            }
        );
        assert_eq!(f.store.get_agent(&agent.id).await.unwrap(), Some(agent));
    }
    f.cleanup().await;
}
