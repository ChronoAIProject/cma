use super::*;
use crate::sandbox::{
    AgentStopReason, SandboxInterruption, SandboxInterruptionCause, SandboxLifecycleAction,
    SandboxLifecycleResult,
};
use std::time::{Duration, UNIX_EPOCH};

#[tokio::test]
async fn legacy_parked_rotation_reopens_only_live_agents_on_qualified_release() {
    const LOST_AT: &str = "2026-09-05T00:31:00Z";
    for (days_parked, include_deleted) in [(9, true), (7, false)] {
        for automatic in [false, true] {
            let (store, id) = parked(Some(SandboxRuntimeImageOrigin::ManagedMachine));
            let live = {
                let mut state = store.lock();
                let row = state.sandboxes.get_mut(&id).unwrap();
                // Older runtime-loss recovery replaced the operation timestamp
                // without updating the admitted request's start time.
                let Some(SandboxLifecycleOperation::ImageRotation { authority, .. }) =
                    &mut row.lifecycle.operation
                else {
                    panic!("expected image rotation");
                };
                authority.requested_at = LOST_AT.into();
                row.lifecycle.interruption = Some(SandboxInterruption {
                    cause: SandboxInterruptionCause::RuntimeUnavailable,
                    detected_at: LOST_AT.into(),
                    memory_limit_mib: row.profile.content.memory_mib,
                });
                row.lifecycle.unpublished_recovery_attempted = !automatic;
                row.updated_at = LOST_AT.into();

                let live = state.agents.values().next().unwrap().clone();
                assert_eq!(live.status, AgentStatus::Paused);
                if include_deleted {
                    let mut deleted = agent("agt_deleted", "native-deleted", 1);
                    deleted.conversation.runtime_generation = Some(1);
                    deleted
                        .transition(
                            AgentStatus::Stopped,
                            NOW.into(),
                            Some(AgentStopReason::Owner),
                        )
                        .unwrap();
                    deleted
                        .transition(AgentStatus::Deleted, NOW.into(), None)
                        .unwrap();
                    state
                        .agent_logs
                        .insert(deleted.id.clone(), vec![log(deleted.id.as_str(), 1, NOW)]);
                    state.agents.insert(deleted.id.clone(), deleted);
                }
                live
            };
            let before = store
                .unpublished_runtime_recovery_snapshot(&id)
                .await
                .unwrap();
            let logs = store.lock().agent_logs.clone();
            let observed_at = UNIX_EPOCH
                + Duration::from_secs(
                    crate::seconds_from_rfc3339(LOST_AT).unwrap() + days_parked * 86_400,
                );
            let result =
                SandboxLifecycleResult::observe(&before.sandbox, None, observed_at, true).unwrap();
            assert_eq!(result.code, Some("runtime_update_parked"));
            assert!(result.actions.contains(&SandboxLifecycleAction::Retire));

            let service = SandboxRuntimeUpdateService::with_released(
                store.clone(),
                Arc::new(PinnedReleasedRuntime::new(
                    "other-lane",
                    Some("image-v3".into()),
                )),
            )
            .with_unpublished_recovery(Arc::new(VerifyOriginalProcesses));
            let after = if automatic {
                service.recover_failed_unpublished(&id).await.unwrap()
            } else {
                let owner = crate::Caller {
                    subject: before.sandbox.owner.clone(),
                    authorization: crate::Authorization::new([crate::Capability::UseOwnSandboxes]),
                };
                assert!(service.can_update(&before.sandbox));
                service.request(&owner, &id, "image-v2").await.unwrap()
            };
            assert_eq!(after.admitted_runtime_update_target(), Some("image-v3"));
            assert_eq!(after.lifecycle.home, before.sandbox.lifecycle.home);
            assert_eq!(after.runtime_update_request().unwrap().automatic, automatic);
            assert!(after.runtime_update_request().unwrap().failure.is_none());
            let Some(SandboxLifecycleOperation::ImageRotation {
                phase: SandboxImageRotationPhase::CheckpointVerification,
                identity,
                ..
            }) = &after.lifecycle.operation
            else {
                panic!("expected recovery to restart at checkpoint verification");
            };
            let [reopened] = identity.agents.as_slice() else {
                panic!("expected only the paused Agent in the rotation identity");
            };
            assert_eq!(reopened.agent_id, live.id);
            assert_eq!(
                Some(reopened.conversation_id.as_str()),
                live.conversation.conversation_id.as_deref()
            );
            let state = store.lock();
            assert_eq!(state.agents.len(), before.agents.len());
            for original in &before.agents {
                assert_eq!(state.agents.get(&original.id), Some(original));
            }
            assert_eq!(state.agent_logs, logs);
        }
    }
}
