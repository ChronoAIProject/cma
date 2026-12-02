use std::sync::Arc;

use super::lifecycle::MajorOpKind;
use super::lifecycle_test_support::{checkpoint, sandbox, NOW};
use super::lifecycle_tests::lease;
use super::store::SandboxStore;
use super::*;
use crate::profiles::store::InMemoryProfileStore;
use crate::{Authorization, Caller, Capability, SubjectId};

const LATER: &str = "2026-09-05T00:31:00Z";
const EXPIRES: &str = "2026-09-05T00:36:00Z";

fn active() -> Sandbox {
    let mut value = sandbox();
    value.runtime.as_mut().unwrap().provision_generation = Some(1);
    value.lifecycle.runtime_generation_high_water = 1;
    value
}

fn claim_capture(value: &mut Sandbox, at: &str) -> u64 {
    value
        .claim_checkpoint_capture("capture-worker".into(), at.into(), EXPIRES.into())
        .unwrap();
    value
        .lifecycle
        .checkpoint_capture
        .as_ref()
        .unwrap()
        .work
        .lease
        .as_ref()
        .unwrap()
        .fence
}

#[test]
fn lifecycle_eligibility_matches_transition_guards_for_status_work_and_claims() {
    for status in [
        SandboxStatus::Provisioning,
        SandboxStatus::Active,
        SandboxStatus::Pausing,
        SandboxStatus::Paused,
        SandboxStatus::Reviving,
        SandboxStatus::Rotating,
        SandboxStatus::Failed,
        SandboxStatus::Retiring,
        SandboxStatus::Retired,
    ] {
        for claimed in [false, true] {
            for pending_credential in [false, true] {
                let mut value = super::runtime_update_test_support::native();
                value.status = status;
                if status == SandboxStatus::Paused {
                    value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
                }
                value.lifecycle.checkpoints.latest = Some(checkpoint(1, NOW));
                if claimed {
                    value.work.lease = Some(SandboxWorkLease {
                        holder: "lifecycle-eligibility-worker".into(),
                        fence: 1,
                        expires_at: EXPIRES.into(),
                    });
                    value.work.next_fence = 2;
                }
                if pending_credential {
                    let mut pending = value.credential.current.clone().unwrap();
                    pending.generation += 1;
                    value.credential.pending = Some(pending);
                }
                let expected_pause =
                    status == SandboxStatus::Active && !claimed && !pending_credential;
                let expected_revive =
                    status == SandboxStatus::Paused && !claimed && !pending_credential;
                assert_eq!(value.pause_eligibility().is_ok(), expected_pause);
                assert_eq!(value.revive_eligibility().is_ok(), expected_revive);

                let mut pausing = value.clone();
                let pause = lease(
                    value.operation_lease(),
                    "pause-sandbox",
                    MajorOpKind::PauseSandbox,
                    LATER,
                );
                assert_eq!(
                    pausing.begin_pause(LATER.into(), None, pause).is_ok(),
                    expected_pause
                );
                if !expected_pause {
                    assert_eq!(pausing, value);
                }

                let mut reviving = value.clone();
                let revive = lease(
                    value.operation_lease(),
                    "revive-sandbox",
                    MajorOpKind::ReviveSandbox,
                    LATER,
                );
                assert_eq!(
                    reviving
                        .begin_revive(SandboxReviveCause::ExplicitRequest, LATER.into(), revive)
                        .is_ok(),
                    expected_revive
                );
                if !expected_revive {
                    assert_eq!(reviving, value);
                }
            }
        }
    }
}

#[test]
fn pause_remains_ineligible_until_checkpoint_writer_release_is_recorded() {
    let mut value = super::runtime_update_test_support::native();
    value.begin_checkpoint_capture(NOW.into()).unwrap();
    let fence = claim_capture(&mut value, NOW);
    let pause = lease(None, "pause-sandbox", MajorOpKind::PauseSandbox, LATER);
    for published in [false, true] {
        if published {
            value
                .publish_captured_checkpoint(
                    checkpoint(1, NOW),
                    "capture-worker",
                    fence,
                    LATER.into(),
                )
                .unwrap();
        }
        assert_eq!(
            value.pause_eligibility(),
            Err(SandboxLifecycleBlocker::CheckpointInProgress)
        );
        let before = value.clone();
        assert!(value
            .begin_pause(LATER.into(), None, pause.clone())
            .is_err());
        assert_eq!(value, before);
    }
    let fence = claim_capture(&mut value, LATER);
    value
        .complete_checkpoint_writer_resume("capture-worker", fence, LATER.into())
        .unwrap();
    assert_eq!(value.pause_eligibility(), Ok(()));
    value.begin_pause(LATER.into(), None, pause).unwrap();
}

#[tokio::test]
async fn busy_lifecycle_refusal_is_typed_preserves_state_and_conceals_foreign_ids() {
    for case in 0..4 {
        let mut value = active();
        let (revive, reason) = match case {
            0 => {
                value.begin_checkpoint_capture(NOW.into()).unwrap();
                (false, SandboxLifecycleBlocker::CheckpointInProgress)
            }
            1 => {
                value.work.lease = Some(SandboxWorkLease {
                    holder: "credential-worker".into(),
                    fence: 1,
                    expires_at: EXPIRES.into(),
                });
                value.work.next_fence = 2;
                (false, SandboxLifecycleBlocker::WorkInProgress)
            }
            2 => {
                let mut pending = value.credential.current.clone().unwrap();
                pending.generation += 1;
                pending.provider_key_id = "fixture-pending-key".into();
                value.credential.key_generation = pending.generation;
                value.credential.pending = Some(pending);
                (false, SandboxLifecycleBlocker::WorkInProgress)
            }
            _ => {
                value.status = SandboxStatus::Paused;
                value.runtime = None;
                value.lifecycle.checkpoints.latest = Some(checkpoint(1, NOW));
                value.work.lease = Some(SandboxWorkLease {
                    holder: "revive-worker".into(),
                    fence: 1,
                    expires_at: EXPIRES.into(),
                });
                value.work.next_fence = 2;
                (true, SandboxLifecycleBlocker::WorkInProgress)
            }
        };
        value.revision = 1;
        let store = Arc::new(InMemorySandboxStore::default());
        store.create_sandbox(value.clone()).await.unwrap();
        let service = SandboxService::new(
            store.clone(),
            Arc::new(InMemoryProfileStore::default()),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        );
        for (subject, expected) in [
            (
                "owner",
                SandboxLifecycleCommandError::SandboxBusy {
                    status: value.status,
                    reason,
                },
            ),
            ("foreign", SandboxLifecycleCommandError::NotFound),
        ] {
            let caller = Caller::new(
                SubjectId(subject.into()),
                Authorization::new([Capability::UseOwnSandboxes]),
            );
            let result = if revive {
                service.revive(&caller, &value.id).await
            } else {
                service.pause(&caller, &value.id).await
            };
            assert_eq!(result, Err(expected));
            assert_eq!(
                store.get_sandbox(&value.id).await.unwrap(),
                Some(value.clone())
            );
        }
        assert_eq!(
            SandboxLifecycleCommandError::SandboxBusy {
                status: value.status,
                reason
            }
            .code(),
            "sandbox_lifecycle_busy"
        );
    }
}
