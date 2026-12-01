use super::*;
use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::lifecycle_test_support::{checkpoint, sandbox, NOW};
use crate::sandbox::lifecycle_tests::lease;
use crate::sandbox::store::{
    validate_lifecycle_mutation, SandboxEventStore, SandboxLifecycleAgentScope,
    SandboxLifecycleExecutionStore, SandboxLifecycleMutation, SandboxMutationGuard, SandboxStore,
    SandboxStoreError, SandboxTransaction, SandboxTransactionStore,
};
use crate::sandbox::{sandbox_checkpoint_due, InMemorySandboxStore, SandboxEventKind};

const RELEASED: &str = "2026-09-05T00:31:00Z";
const BEFORE: &str = "2026-09-05T00:32:59Z";
const BOUNDARY: &str = "2026-09-05T00:33:00Z";
const EXPIRES: &str = "2026-09-05T00:40:00Z";

fn active() -> Sandbox {
    let mut current = sandbox();
    current.runtime.as_mut().unwrap().provision_generation = Some(1);
    current.lifecycle.runtime_generation_high_water = 1;
    current.lifecycle.checkpoints.latest = Some(checkpoint(1, "2026-09-05T00:00:00Z"));
    current
}

fn failed_capture() -> Sandbox {
    failed_capture_from(active())
}

fn failed_capture_from(mut current: Sandbox) -> Sandbox {
    current.begin_checkpoint_capture(NOW.into()).unwrap();
    current
        .claim_checkpoint_capture("capture".into(), NOW.into(), EXPIRES.into())
        .unwrap();
    current
        .require_checkpoint_writer_resume("capture", 1, RELEASED.into())
        .unwrap();
    current
        .claim_checkpoint_capture("resume".into(), RELEASED.into(), EXPIRES.into())
        .unwrap();
    current
}

fn completed_capture() -> Sandbox {
    let mut current = failed_capture();
    current
        .complete_checkpoint_writer_resume("resume", 2, RELEASED.into())
        .unwrap();
    current
}

fn mutation(current: &Sandbox, next: Sandbox, at: &str) -> SandboxLifecycleMutation {
    SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(current),
        sandbox: next,
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: at.into(),
        events: Vec::new(),
    }
}

fn forged_early_begin(current: &Sandbox, at: &str) -> SandboxLifecycleMutation {
    let mut next = current.clone();
    next.lifecycle.checkpoint_capture_completed_at = None;
    next.begin_checkpoint_capture(at.into()).unwrap();
    next.lifecycle.checkpoint_capture_completed_at =
        current.lifecycle.checkpoint_capture_completed_at.clone();
    mutation(current, next, at)
}

#[test]
fn failed_capture_completion_survives_restart_and_defers_only_new_periodic_capture() {
    let debt = failed_capture();
    let mut encoded = serde_json::to_value(&debt).unwrap();
    assert!(encoded["lifecycle"]
        .as_object_mut()
        .unwrap()
        .remove("checkpoint_capture_completed_at")
        .is_none());
    let mut recovered: Sandbox = serde_json::from_value(encoded).unwrap();
    assert_eq!(recovered, debt);
    assert!(recovered
        .lifecycle
        .checkpoint_capture_completed_at
        .is_none());
    assert!(recovered
        .complete_checkpoint_writer_resume("resume", 3, RELEASED.into())
        .is_err());
    assert_eq!(recovered, debt);
    recovered
        .complete_checkpoint_writer_resume("resume", 2, RELEASED.into())
        .unwrap();
    assert_eq!(recovered.lifecycle.checkpoints, debt.lifecycle.checkpoints);
    assert_eq!(
        recovered
            .lifecycle
            .checkpoint_capture_completed_at
            .as_deref(),
        Some(RELEASED)
    );
    assert!(recovered.accepts_agent_and_workspace_admission());
    let restored: Sandbox =
        serde_json::from_value(serde_json::to_value(&recovered).unwrap()).unwrap();
    assert_eq!(restored, recovered);
    for at in [RELEASED, BEFORE, "invalid"] {
        let mut next = restored.clone();
        assert!(!sandbox_checkpoint_due(&next, at));
        assert!(next.begin_checkpoint_capture(at.into()).is_err());
        assert_eq!(next, restored);
    }
    assert!(sandbox_checkpoint_due(&restored, BOUNDARY));
    let mut next = restored.clone();
    next.begin_checkpoint_capture(BOUNDARY.into()).unwrap();
    assert_eq!(
        next.lifecycle.checkpoint_capture_completed_at,
        restored.lifecycle.checkpoint_capture_completed_at
    );
}

#[test]
fn legacy_without_a_completed_capture_does_not_invent_a_cooldown() {
    let mut current = active();
    current.updated_at = NOW.into();
    let encoded = serde_json::to_value(&current).unwrap();
    assert!(encoded["lifecycle"]
        .get("checkpoint_capture_completed_at")
        .is_none());
    let mut restored: Sandbox = serde_json::from_value(encoded).unwrap();
    assert!(sandbox_checkpoint_due(&restored, NOW));
    restored.begin_checkpoint_capture(NOW.into()).unwrap();
    assert!(restored.lifecycle.checkpoint_capture_completed_at.is_none());
}

#[test]
fn cooldown_does_not_delay_manual_pause_rotation_retirement_or_runtime_loss_recovery() {
    let mut current = failed_capture_from(crate::sandbox::runtime_update_test_support::native());
    current
        .complete_checkpoint_writer_resume("resume", 2, RELEASED.into())
        .unwrap();
    assert!(!current.checkpoint_capture_cooldown_elapsed(RELEASED));
    let mut paused = current.clone();
    let pause = lease(
        paused.operation_lease(),
        "pause",
        MajorOpKind::PauseSandbox,
        RELEASED,
    );
    paused.begin_pause(RELEASED.into(), None, pause).unwrap();
    let mut rotated = current.clone();
    let update = lease(
        rotated.operation_lease(),
        "update",
        MajorOpKind::UpdateSandboxImage,
        RELEASED,
    );
    rotated
        .request_runtime_update("image-v2".into(), false, RELEASED.into())
        .unwrap();
    rotated
        .begin_image_rotation("image-v2".into(), RELEASED.into(), update)
        .unwrap();
    let mut retired = current.clone();
    let retirement = lease(
        retired.operation_lease(),
        "retire",
        MajorOpKind::RetireSandbox,
        RELEASED,
    );
    retired
        .begin_retirement(RELEASED.into(), retirement)
        .unwrap();
    let mut recovered = current.clone();
    recovered
        .recover_runtime_loss(&[], false, RELEASED.into())
        .unwrap();
    for next in [paused, rotated, retired, recovered] {
        assert_eq!(
            next.lifecycle.checkpoint_capture_completed_at,
            current.lifecycle.checkpoint_capture_completed_at
        );
    }
}

#[test]
fn cooldown_is_minted_only_by_exact_resume_completion_and_never_backdated() {
    let current = failed_capture();
    for at in ["invalid", "2026-09-05T00:29:59Z", NOW] {
        let mut next = current.clone();
        assert!(next
            .complete_checkpoint_writer_resume("resume", 2, at.into())
            .is_err());
        assert_eq!(next, current);
    }
    let mut retried = current.clone();
    retried
        .retry_checkpoint_capture(BOUNDARY.into(), "resume", 2, RELEASED.into())
        .unwrap();
    assert!(retried.lifecycle.checkpoint_capture_completed_at.is_none());
    retried
        .claim_checkpoint_capture("recovery".into(), BOUNDARY.into(), EXPIRES.into())
        .unwrap();
    retried
        .complete_checkpoint_writer_resume("recovery", 3, BOUNDARY.into())
        .unwrap();
    assert_eq!(
        retried.lifecycle.checkpoint_capture_completed_at.as_deref(),
        Some(BOUNDARY)
    );
    let completed = completed_capture();
    for timestamp in [None, Some(NOW), Some(BOUNDARY), Some("invalid")] {
        let mut forged = completed.clone();
        forged.lifecycle.checkpoint_capture_completed_at = timestamp.map(str::to_owned);
        assert!(completed
            .validate_checkpoint_capture_successor(&forged)
            .is_err());
        let mut forged = completed.clone();
        forged.lifecycle.checkpoint_capture_completed_at = timestamp.map(str::to_owned);
        assert!(
            validate_lifecycle_mutation(&current, &[], &mutation(&current, forged, RELEASED))
                .is_err()
        );
    }
    let mut invalid = completed;
    invalid.lifecycle.checkpoint_capture_completed_at = Some("invalid".into());
    assert!(invalid.validate().is_err());
    let current = active();
    let mut minted = current.clone();
    minted.lifecycle.checkpoint_capture_completed_at = Some(RELEASED.into());
    assert!(current
        .validate_checkpoint_capture_successor(&minted)
        .is_err());
}

#[tokio::test]
async fn memory_cooldown_rejects_forged_begin_and_generic_timestamp_changes_atomically() {
    let store = InMemorySandboxStore::default();
    let mut debt = failed_capture();
    debt.revision = 1;
    store.create_sandbox(debt.clone()).await.unwrap();
    let mut current = debt.clone();
    current
        .complete_checkpoint_writer_resume("resume", 2, RELEASED.into())
        .unwrap();
    store
        .commit_sandbox_lifecycle(mutation(&debt, current.clone(), RELEASED))
        .await
        .unwrap();
    let events = store.sandbox_events(&current.id, 0, 100).await.unwrap();
    for at in [RELEASED, BEFORE] {
        assert_eq!(
            store
                .commit_sandbox_lifecycle(forged_early_begin(&current, at))
                .await,
            Err(SandboxStoreError::Conflict)
        );
    }
    for timestamp in [None, Some(NOW), Some(BOUNDARY)] {
        let mut forged = current.clone();
        forged.lifecycle.checkpoint_capture_completed_at = timestamp.map(str::to_owned);
        forged.revision += 1;
        assert_eq!(
            store.save_sandbox(current.revision, forged.clone()).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            store
                .commit(SandboxTransaction::SaveSandboxAndAppend {
                    command_revival: None,
                    released_runtime: None,
                    expected_revision: current.revision,
                    sandbox: Box::new(forged),
                    event_at: RELEASED.into(),
                    event: SandboxEventKind::Created,
                })
                .await,
            Err(SandboxStoreError::Conflict)
        );
    }
    assert_eq!(
        store.get_sandbox(&current.id).await.unwrap(),
        Some(current.clone())
    );
    assert_eq!(
        store.sandbox_events(&current.id, 0, 100).await.unwrap(),
        events
    );
    let mut next = current.clone();
    next.begin_checkpoint_capture(BOUNDARY.into()).unwrap();
    store
        .commit_sandbox_lifecycle(mutation(&current, next.clone(), BOUNDARY))
        .await
        .unwrap();
    assert_eq!(store.get_sandbox(&current.id).await.unwrap(), Some(next));
}

mod lease_and_retry {
    use super::super::tests::{active, claim, fence, mutation, EXPIRES, HOLDER, LATER};
    use crate::sandbox::lifecycle::MajorOpKind;
    use crate::sandbox::lifecycle_execution_tests::seed_pause;
    use crate::sandbox::lifecycle_test_support::{checkpoint, NOW};
    use crate::sandbox::lifecycle_tests::lease;
    use crate::sandbox::store::{SandboxLifecycleExecutionStore, SandboxStore, SandboxStoreError};
    use crate::sandbox::*;

    #[test]
    fn late_lifecycle_retry_requires_fresh_capture_for_pause_and_image_rotation() {
        for rotation in [false, true] {
            for parked in [false, true] {
                let mut value = active();
                if rotation {
                    let identity = SandboxRotationIdentity::capture(&value, &[]).unwrap();
                    value
                        .lifecycle
                        .start_image_rotation(&value.id, NOW.into(), "image-v2".into(), identity)
                        .unwrap();
                    value
                        .transition(SandboxStatus::Rotating, NOW.into(), None)
                        .unwrap();
                    value.hydrate_operation_lease(Some(lease(
                        None,
                        "phase-rotation",
                        MajorOpKind::UpdateSandboxImage,
                        NOW,
                    )));
                } else {
                    seed_pause(&mut value, None);
                }
                let claim_work = |value: &mut Sandbox| {
                    value
                        .work
                        .claim(HOLDER.into(), LATER, EXPIRES.into())
                        .unwrap();
                    value.work.lease.as_ref().unwrap().fence
                };
                let fence = claim_work(&mut value);
                value
                    .publish_lifecycle_checkpoint(checkpoint(1, NOW), HOLDER, fence, LATER.into())
                    .unwrap();
                if parked {
                    let fence = claim_work(&mut value);
                    value
                        .complete_lifecycle_agent_pause(HOLDER, fence, LATER.into())
                        .unwrap();
                }
                let fence = claim_work(&mut value);
                let current = value.clone();
                let authority = current.lifecycle.operation.as_ref().unwrap().authority();
                assert!(value
                    .retry_lifecycle_after_writer_resume(
                        LATER.into(),
                        HOLDER,
                        fence + 1,
                        LATER.into()
                    )
                    .is_err());
                assert_eq!(value, current);
                value
                    .retry_lifecycle_after_writer_resume(LATER.into(), HOLDER, fence, LATER.into())
                    .unwrap();
                let renewed = value.lifecycle.operation.as_ref().unwrap();
                assert_eq!(renewed.authority().operation_id, authority.operation_id);
                assert_ne!(
                    renewed.authority().writer_resume_token,
                    authority.writer_resume_token
                );
                assert_eq!(renewed.authority().writer_resume_generation, 1);
                assert!(renewed.checkpoint_epoch().is_none());
                assert_eq!(value.lifecycle.checkpoints, current.lifecycle.checkpoints);
                let retry = mutation(&current, value.clone());
                crate::sandbox::store::validate_lifecycle_mutation(&current, &[], &retry).unwrap();
                let mut forged = retry.clone();
                match forged.sandbox.lifecycle.operation.as_mut().unwrap() {
                    SandboxLifecycleOperation::Pause {
                        checkpoint_epoch, ..
                    }
                    | SandboxLifecycleOperation::ImageRotation {
                        checkpoint_epoch, ..
                    } => {
                        *checkpoint_epoch = Some(1);
                    }
                    _ => unreachable!(),
                }
                assert!(
                    crate::sandbox::store::validate_lifecycle_mutation(&current, &[], &forged)
                        .is_err()
                );
                let mut forged = retry;
                forged.sandbox.lifecycle.checkpoints.latest = None;
                assert!(
                    crate::sandbox::store::validate_lifecycle_mutation(&current, &[], &forged)
                        .is_err()
                );
                let fence = claim_work(&mut value);
                assert_eq!(value.next_lifecycle_checkpoint_epoch().unwrap(), 2);
                value
                    .publish_lifecycle_checkpoint(checkpoint(2, LATER), HOLDER, fence, LATER.into())
                    .unwrap();
                assert_eq!(
                    value
                        .lifecycle
                        .operation
                        .as_ref()
                        .unwrap()
                        .checkpoint_epoch(),
                    Some(2)
                );
                assert!(value.lifecycle.checkpoints.previous.is_none());
            }
        }
    }

    #[tokio::test]
    async fn checkpoint_renewal_is_exact_fenced_unexpired_and_capture_only() {
        let store = InMemorySandboxStore::default();
        let mut current = active();
        current.revision = 1;
        store.create_sandbox(current.clone()).await.unwrap();
        let mut begun = current.clone();
        begun.begin_checkpoint_capture(LATER.into()).unwrap();
        store
            .commit_sandbox_lifecycle(mutation(&current, begun.clone()))
            .await
            .unwrap();
        let mut claimed = begun.clone();
        claim(&mut claimed);
        store
            .commit_sandbox_lifecycle(mutation(&begun, claimed.clone()))
            .await
            .unwrap();
        let at = "2026-09-05T00:32:00Z";
        let expires = "2026-09-05T00:37:00Z";
        let mut renewed = claimed.clone();
        renewed
            .renew_checkpoint_capture(HOLDER, fence(&claimed), at.into(), expires.into())
            .unwrap();
        let mut valid = mutation(&claimed, renewed.clone());
        valid.appended_at = at.into();
        for change in [0, 1, 2] {
            let mut invalid = valid.clone();
            let capture = invalid
                .sandbox
                .lifecycle
                .checkpoint_capture
                .as_mut()
                .unwrap();
            match change {
                0 => capture.phase = SandboxCheckpointCapturePhase::ResumeWriters,
                1 => capture.authority.writer_resume_token = Some("a".repeat(64)),
                _ => capture.work.attempts += 1,
            }
            assert!(store.commit_sandbox_lifecycle(invalid).await.is_err());
            assert_eq!(
                store.get_sandbox(&current.id).await.unwrap(),
                Some(claimed.clone())
            );
        }
        store.commit_sandbox_lifecycle(valid.clone()).await.unwrap();
        assert_eq!(
            store.commit_sandbox_lifecycle(valid).await,
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(fence(&renewed), fence(&claimed));
        assert_eq!(
            renewed
                .lifecycle
                .checkpoint_capture
                .as_ref()
                .unwrap()
                .authority,
            claimed
                .lifecycle
                .checkpoint_capture
                .as_ref()
                .unwrap()
                .authority
        );
        assert_eq!(
            renewed
                .lifecycle
                .checkpoint_capture
                .as_ref()
                .unwrap()
                .work
                .attempts,
            0
        );
        for (holder, lease_fence, at, until) in [
            ("other", fence(&claimed), at, "2026-09-05T00:38:00Z"),
            (HOLDER, fence(&claimed) + 1, at, "2026-09-05T00:38:00Z"),
            (HOLDER, fence(&claimed), expires, "2026-09-05T00:38:00Z"),
            (HOLDER, fence(&claimed), at, EXPIRES),
        ] {
            let mut value = renewed.clone();
            assert!(value
                .renew_checkpoint_capture(holder, lease_fence, at.into(), until.into())
                .is_err());
            assert_eq!(value, renewed);
        }
        let mut resuming = renewed.clone();
        resuming
            .require_checkpoint_writer_resume(HOLDER, fence(&renewed), at.into())
            .unwrap();
        resuming
            .claim_checkpoint_capture(HOLDER.into(), at.into(), expires.into())
            .unwrap();
        let before = resuming.clone();
        assert!(resuming
            .renew_checkpoint_capture(HOLDER, fence(&before), at.into(), expires.into())
            .is_err());
        assert_eq!(resuming, before);
    }
}
