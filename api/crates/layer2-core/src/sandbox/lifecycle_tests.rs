use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::lifecycle_test_support::{sandbox, NOW};
use super::runtime_update_test_support::native;
use super::*;

const LATER: &str = "2026-09-05T00:31:00Z";

pub(super) fn lease(
    previous: Option<&ActiveOpLease>,
    id: &str,
    kind: MajorOpKind,
    at: &str,
) -> ActiveOpLease {
    let now_ms = i64::try_from(crate::seconds_from_rfc3339(at).unwrap())
        .unwrap()
        .checked_mul(1_000)
        .unwrap();
    ActiveOpLease::successor(previous, id.into(), kind, "test-member".into(), now_ms).unwrap()
}

#[test]
fn pause_and_update_takeover_preserve_the_original_effect_authority() {
    for kind in [MajorOpKind::PauseSandbox, MajorOpKind::UpdateSandboxImage] {
        let admitted = lease(None, "initial-operation", kind, NOW);
        let takeover = admitted
            .take_over("replacement-member".into(), admitted.lease_until_ms)
            .unwrap();
        assert!(takeover.op_fence > admitted.op_fence);
        assert_eq!(takeover.deadline_at_ms, admitted.deadline_at_ms);
        assert_eq!(takeover.originating_fence(), admitted.op_fence);
        assert_eq!(
            takeover.effect_keys("sbx_lifecycle"),
            admitted.effect_keys("sbx_lifecycle")
        );
    }
}

#[test]
fn pause_reserves_one_numbered_operation_and_retains_home_identity() {
    let mut value = native();
    let notice = inactivity_pause_notice(15);
    let expected_revision = value.revision;
    let source = value.lifecycle.select_home_recovery().unwrap();
    let admitted = lease(None, "pause-sandbox", MajorOpKind::PauseSandbox, NOW);
    value
        .begin_pause(NOW.into(), Some(notice.clone()), admitted.clone())
        .unwrap();

    assert_eq!(value.status, SandboxStatus::Pausing);
    assert_eq!(value.revision, expected_revision + 1);
    assert_eq!(value.in_flight_operation(), Some(&admitted));
    assert_eq!(admitted.phase, OpExecPhase::Executing);
    assert_eq!(
        value.lifecycle.paused_notice.as_deref(),
        Some(notice.as_str())
    );
    assert_eq!(value.lifecycle.home_recovery, source);
    assert!(value.lifecycle.checkpoints.latest.is_none());
    value.validate().unwrap();

    let mut restored: Sandbox =
        serde_json::from_value(serde_json::to_value(&value).unwrap()).unwrap();
    restored.hydrate_operation_lease(Some(admitted));
    assert_eq!(restored, value);
}

#[test]
fn revive_retains_the_exact_suspended_runtime_and_home() {
    let mut value = paused_sandbox();
    value.lifecycle.paused_notice = Some(inactivity_pause_notice(15));
    let home = value.lifecycle.select_home_recovery().unwrap();
    let runtime = value.lifecycle.suspended_runtime.clone();
    let admitted = lease(None, "revive-sandbox", MajorOpKind::ReviveSandbox, NOW);
    value.begin_revive(NOW.into(), admitted.clone()).unwrap();

    assert_eq!(value.status, SandboxStatus::Reviving);
    assert_eq!(value.in_flight_operation(), Some(&admitted));
    assert_eq!(value.lifecycle.home_recovery, home);
    assert_eq!(value.lifecycle.suspended_runtime, runtime);
    assert!(value.lifecycle.checkpoints.latest.is_none());
    value.validate().unwrap();
}

#[test]
fn revive_after_an_unlaunched_rollback_uses_the_suspended_generation() {
    let mut value = paused_sandbox();
    value.lifecycle.home_recovery = value.lifecycle.select_home_recovery().unwrap();
    let stopped = value
        .lifecycle
        .suspended_runtime
        .as_ref()
        .unwrap()
        .provision_generation;
    value.lifecycle.runtime_generation_high_water += 1;
    value.validate().unwrap();

    let admitted = lease(None, "readmitted-revive", MajorOpKind::ReviveSandbox, NOW);
    value.begin_revive(NOW.into(), admitted).unwrap();
    assert_eq!(
        Some(value.retained_home_recovery().unwrap().source_generation),
        stopped,
        "Revive must name the stopped predecessor after an unlaunched reservation"
    );
}

#[test]
fn image_rotation_preserves_its_target_and_rollback_image_under_one_operation() {
    let mut value = native();
    let original = value.runtime.as_ref().unwrap().runtime_version.clone();
    value
        .request_runtime_update("image-v2".into(), false, NOW.into())
        .unwrap();
    let admitted = lease(None, "update-image", MajorOpKind::UpdateSandboxImage, NOW);
    value
        .begin_image_rotation("image-v2".into(), NOW.into(), admitted.clone())
        .unwrap();

    assert_eq!(value.status, SandboxStatus::Rotating);
    assert_eq!(value.in_flight_operation(), Some(&admitted));
    assert_eq!(value.admitted_runtime_update_target(), Some("image-v2"));
    assert_eq!(
        value.lifecycle.rollback_image.as_deref(),
        Some(original.as_str())
    );
    value.validate().unwrap();
}

#[test]
fn lifecycle_admission_refuses_missing_home_and_wrong_operation() {
    let mut missing = sandbox();
    missing.status = SandboxStatus::Paused;
    missing.runtime = None;
    assert!(missing.validate().is_err());

    let mut pausing = native();
    let previous = pausing.clone();
    let unrelated = lease(None, "revive-other", MajorOpKind::ReviveSandbox, NOW);
    assert!(pausing.begin_pause(NOW.into(), None, unrelated).is_err());
    assert_eq!(pausing, previous);
}

#[test]
fn retirement_preempts_and_fences_an_in_progress_lifecycle_operation() {
    let mut value = native();
    let previous = lease(None, "pause-sandbox", MajorOpKind::PauseSandbox, NOW);
    value
        .begin_pause(NOW.into(), None, previous.clone())
        .unwrap();
    let retirement = lease(
        Some(&previous),
        "retire-sandbox",
        MajorOpKind::RetireSandbox,
        LATER,
    );
    value
        .begin_retirement(LATER.into(), retirement.clone())
        .unwrap();

    assert_eq!(value.status, SandboxStatus::Retiring);
    assert_eq!(value.in_flight_operation(), Some(&retirement));
    assert!(retirement.op_fence > previous.op_fence);
    assert!(value.lifecycle.paused_notice.is_none());
    value.validate().unwrap();
}

#[test]
fn lifecycle_begin_failures_are_atomic_at_revision_overflow() {
    let mut pausing = native();
    pausing.revision = u64::MAX;
    let original = pausing.clone();
    let pause = lease(None, "pause-sandbox", MajorOpKind::PauseSandbox, NOW);
    assert!(pausing
        .begin_pause(NOW.into(), None, pause.clone())
        .is_err());
    assert_eq!(pausing, original);

    let mut reviving = paused_sandbox();
    reviving.revision = u64::MAX;
    let original = reviving.clone();
    let revive = lease(None, "revive-sandbox", MajorOpKind::ReviveSandbox, NOW);
    assert!(reviving.begin_revive(NOW.into(), revive).is_err());
    assert_eq!(reviving, original);

    let mut rotating = native();
    rotating
        .request_runtime_update("image-v2".into(), false, NOW.into())
        .unwrap();
    rotating.revision = u64::MAX;
    let original = rotating.clone();
    let update = lease(None, "update-image", MajorOpKind::UpdateSandboxImage, NOW);
    assert!(rotating
        .begin_image_rotation("image-v2".into(), NOW.into(), update)
        .is_err());
    assert_eq!(rotating, original);

    let mut retiring = native();
    retiring
        .begin_pause(NOW.into(), None, pause.clone())
        .unwrap();
    retiring.revision = u64::MAX;
    let original = retiring.clone();
    let retirement = lease(
        Some(&pause),
        "retire-sandbox",
        MajorOpKind::RetireSandbox,
        LATER,
    );
    assert!(retiring.begin_retirement(LATER.into(), retirement).is_err());
    assert_eq!(retiring, original);
}

#[test]
fn malformed_pause_notice_is_rejected_before_authority_allocation() {
    let mut value = native();
    let original = value.clone();
    let pause = lease(None, "pause-sandbox", MajorOpKind::PauseSandbox, NOW);
    assert!(value
        .begin_pause(NOW.into(), Some("x".repeat(513)), pause)
        .is_err());
    assert_eq!(value, original);
}

fn paused_sandbox() -> Sandbox {
    let mut value = native();
    value.status = SandboxStatus::Paused;
    value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    value
}

#[test]
fn sandbox_validation_returns_the_first_invalid_retained_stage() {
    use super::checkpoint_capture::CheckpointCaptureWork;

    let mut value = sandbox();
    value.work.execution = Some(ProvisioningExecution {
        command_timeout_seconds: 0,
        ..ProvisioningExecution::default()
    });
    value.name.clear();
    let max_workspaces = value.limits.max_workspaces;
    let revision = value.revision;
    value.limits.max_workspaces = 0;
    value.revision = 0;
    value.failure = Some(TypedFailure {
        class: "test_failure".into(),
        detail: "unexpected failure on an active sandbox".into(),
    });
    value.work.retirement_credential_recovery = Some(RetirementCredentialRecovery {
        newer_than_ms: 0,
        expected_scope: [0; 32],
        previous_token_generation: None,
        authorization_updated: false,
        admitted: None,
    });
    value.credential.service_grants.push(SandboxServiceGrant {
        services: Vec::new(),
        authorized_by: value.owner.clone(),
        authorized_at: NOW.into(),
        credential_generation_floor: 1,
    });
    value.work.next_fence = 0;
    value.lifecycle.next_authority = 0;
    value.lifecycle.runtime_generation_high_water = 1;
    value.runtime.as_mut().unwrap().provision_generation = Some(2);
    value.lifecycle.checkpoint_capture = Some(SandboxCheckpointCapture {
        capture_id: String::new(),
        started_at: NOW.into(),
        runtime: value.runtime.clone().unwrap(),
        checkpoint_epoch: 1,
        phase: SandboxCheckpointCapturePhase::Capture,
        work: CheckpointCaptureWork {
            ready_at: NOW.into(),
            next_fence: 1,
            attempts: 0,
            lease: None,
        },
    });
    value.retired_at = Some(NOW.into());

    let invalid = |field| Err(SandboxModelError::invalid_value(field));
    assert_eq!(value.validate(), invalid("provisioning.execution"));
    value.work.execution = None;
    assert_eq!(value.validate(), invalid("sandbox.name"));
    value.name = "sandbox".into();
    assert_eq!(value.validate(), invalid("sandbox.limits"));
    value.limits.max_workspaces = max_workspaces;
    assert_eq!(value.validate(), invalid("sandbox.revision"));
    value.revision = revision;
    assert_eq!(value.validate(), invalid("sandbox.failure"));
    value.failure = None;
    assert_eq!(
        value.validate(),
        invalid("sandbox.work.retirement_credential_recovery")
    );
    value.work.retirement_credential_recovery = None;
    assert_eq!(value.validate(), invalid("sandbox.credential_or_work"));
    value.work.next_fence = 1;
    assert_eq!(value.validate(), invalid("sandbox.service_access"));
    value.credential.service_grants.clear();
    assert_eq!(value.validate(), invalid("sandbox.lifecycle"));
    value.lifecycle.next_authority = 1;
    assert_eq!(value.validate(), invalid("sandbox.runtime_generation"));
    value.runtime.as_mut().unwrap().provision_generation = None;
    assert_eq!(value.validate(), invalid("sandbox.checkpoint_capture"));
    value.lifecycle.checkpoint_capture = None;
    assert_eq!(value.validate(), invalid("sandbox.retired_at"));
    value.retired_at = None;
    assert_eq!(value.validate(), Ok(()));
}

#[test]
fn retained_credential_validation_uses_the_original_connection_and_provider_keys() {
    use crate::ServiceId;

    let mut value = sandbox();
    let git = ServiceId::new("git");
    value.credential.source = SandboxCredentialSource::ManagedConnection {
        initial: InitialServiceConnection {
            selection: ServiceConnectionSelection {
                service: git.clone(),
                connection_id: "original-connection".into(),
            },
            requirement: RepositoryCredentialRequirement::PrivateRepositoryRead,
            repository: "owner/repository".into(),
        },
    };
    assert!(value.credential.source.validate());
    assert!(!SandboxCredentialSource::Provided {
        key_sha256: "invalid-digest".into(),
    }
    .validate());
    assert_eq!(
        value.validate(),
        Err(SandboxModelError::invalid_value(
            "sandbox.credential_or_work"
        ))
    );
    value.credential.reaches.push(git);
    assert_eq!(value.validate(), Ok(()));

    let current = value
        .credential
        .current
        .as_ref()
        .unwrap()
        .provider_key_id
        .clone();
    value.credential.revoke_debt = vec![
        SandboxRevokeDebt {
            provider_key_id: "earlier-provider-key".into(),
            queued_at: NOW.into(),
        },
        SandboxRevokeDebt {
            provider_key_id: current,
            queued_at: NOW.into(),
        },
    ];
    assert_eq!(
        value.validate(),
        Err(SandboxModelError::invalid_value(
            "sandbox.credential_or_work"
        ))
    );
    value.credential.revoke_debt[1].provider_key_id = "older-provider-key".into();
    assert_eq!(value.validate(), Ok(()));
}
