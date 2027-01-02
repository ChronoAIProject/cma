use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::lifecycle_test_support::NOW;
use super::runtime_update_test_support::native;
use super::*;

const HOLDER: &str = "runtime-update-test";

pub(super) fn image(digit: char) -> String {
    format!(
        "registry.example/runtime@sha256:{}",
        digit.to_string().repeat(64)
    )
}

pub(super) fn successor(sandbox: &Sandbox, kind: MajorOpKind) -> ActiveOpLease {
    let at_ms = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    ActiveOpLease::successor(
        sandbox.operation_lease(),
        format!("operation-{}", sandbox.revision),
        kind,
        HOLDER.into(),
        at_ms,
    )
    .unwrap()
}

pub(super) fn pause(value: &mut Sandbox) {
    let original = value.runtime.clone();
    let lease = successor(value, MajorOpKind::PauseSandbox);
    value
        .begin_pause(NOW.into(), Some("Paused by you.".into()), lease.clone())
        .unwrap();
    assert_eq!(value.in_flight_operation(), Some(&lease));
    value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    value
        .transition(SandboxStatus::Paused, NOW.into(), None)
        .unwrap();
    assert_eq!(
        value.lifecycle.suspended_runtime.as_deref(),
        original.as_ref()
    );
    assert_eq!(value.operation_lease(), Some(&lease));
    assert!(value.in_flight_operation().is_none());
    value.validate().unwrap();
}

pub(super) fn admit(value: &mut Sandbox) {
    let target = image('b');
    let lease = successor(value, MajorOpKind::UpdateSandboxImage);
    value
        .request_runtime_update(target.clone(), false, NOW.into())
        .unwrap();
    value
        .begin_image_rotation(target, NOW.into(), lease)
        .unwrap();
}

pub(super) fn provision(value: &mut Sandbox) {
    let home = value.lifecycle.home.clone();
    let lease = value.in_flight_operation().unwrap().clone();
    if value.lifecycle.suspended_runtime.is_none() {
        value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    }
    let old = value.lifecycle.suspended_runtime.as_deref().unwrap();
    let target = value
        .admitted_runtime_update_target()
        .unwrap_or(&old.runtime_version);
    let binding = RuntimeBinding {
        runtime_id: old.runtime_id.clone(),
        runtime_version: target.into(),
        boot_id: Some(if old.boot_id.as_deref() == Some(&"c".repeat(32)) {
            "d".repeat(32)
        } else {
            "c".repeat(32)
        }),
        provision_generation: Some(value.lifecycle.runtime_generation_high_water + 1),
        bound_at: NOW.into(),
    };
    let mut wrong = binding.clone();
    wrong.runtime_id = "foreign".into();
    assert!(value.validate_resumed_binding(&wrong).is_err());
    wrong = binding.clone();
    wrong.runtime_version = image('f');
    assert!(value.validate_resumed_binding(&wrong).is_err());
    value.lifecycle.runtime_generation_high_water = binding.provision_generation.unwrap();
    value.lifecycle.suspended_runtime = None;
    value.runtime = Some(binding);
    assert_eq!(value.in_flight_operation(), Some(&lease));
    assert_eq!(value.lifecycle.home, home);
    value.validate().unwrap();
}

fn finish(value: &mut Sandbox) {
    if value.status == SandboxStatus::Rotating {
        let request = value
            .lifecycle
            .runtime_update
            .as_mut()
            .unwrap()
            .request
            .as_mut()
            .unwrap();
        request.completed_at = Some(NOW.into());
        request.failure = None;
        value.lifecycle.rollback_image = None;
    }
    value.lifecycle.home_recovery = None;
    value.lifecycle.paused_notice = None;
    value
        .transition(SandboxStatus::Active, NOW.into(), None)
        .unwrap();
    value.validate().unwrap();
}

fn assert_readback(value: &Sandbox) {
    let mut readback: Sandbox =
        serde_json::from_slice(&serde_json::to_vec(value).unwrap()).unwrap();
    readback.hydrate_operation_lease(value.operation_lease().cloned());
    readback
        .hydrate_pending_followup_update(value.pending_followup_update().map(str::to_owned))
        .unwrap();
    readback
        .lifecycle
        .rollback_image
        .clone_from(&value.lifecycle.rollback_image);
    assert_eq!(&readback, value);
}

fn fail_update(value: &mut Sandbox) -> ActiveOpLease {
    let lease = value.in_flight_operation().unwrap().clone();
    let failure = TypedFailure {
        class: "runtime_update_failed".into(),
        detail: "Fixture failure".into(),
    };
    let mut foreign = lease.clone();
    foreign.op_id.push_str("-foreign");
    let prior = value.clone();
    assert!(value
        .park_failed_runtime_update(failure.clone(), &foreign, NOW.into())
        .is_err());
    assert_eq!(*value, prior);
    value
        .park_failed_runtime_update(failure.clone(), &lease, NOW.into())
        .unwrap();
    assert_eq!(
        value.runtime_update_request().unwrap().failure,
        Some(failure)
    );
    let rollback = value.in_flight_operation().unwrap();
    assert_eq!(rollback.phase, OpExecPhase::FencingRollback);
    assert_eq!(rollback.op_id, lease.op_id);
    assert_eq!(rollback.op_fence, lease.op_fence);
    assert_eq!(rollback.deadline_at_ms, lease.deadline_at_ms);
    rollback.clone()
}

#[test]
fn runtime_update_preserves_home_crd_across_all_restart_boundaries() {
    let mut value = native();
    let original = value.clone();
    admit(&mut value);
    assert_readback(&value);
    value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    assert_eq!(
        value.lifecycle.suspended_runtime.as_deref(),
        original.runtime.as_ref()
    );
    assert_readback(&value);
    provision(&mut value);
    assert_readback(&value);
    finish(&mut value);
    assert_readback(&value);
    assert_eq!(value.status, SandboxStatus::Active);
    assert_eq!(value.lifecycle.home, original.lifecycle.home);
    assert_eq!(
        value.runtime.as_ref().unwrap().runtime_id,
        original.runtime.unwrap().runtime_id
    );
    assert_eq!(
        value
            .runtime_update_request()
            .unwrap()
            .completed_at
            .as_deref(),
        Some(NOW)
    );
    assert_eq!(value.profile, original.profile);
}

#[test]
fn runtime_update_rollback_returns_to_paused_on_the_original_home() {
    let mut value = native();
    let original = value.clone();
    admit(&mut value);
    let rollback = fail_update(&mut value);
    value.lifecycle.suspended_runtime = value.runtime.take().map(Box::new);
    value
        .transition(SandboxStatus::Paused, NOW.into(), None)
        .unwrap();
    value.validate().unwrap();
    assert_eq!(value.status, SandboxStatus::Paused);
    assert_eq!(value.lifecycle.home, original.lifecycle.home);
    assert_eq!(value.retained_runtime_binding(), original.runtime.as_ref());
    assert_eq!(value.operation_lease(), Some(&rollback));
}

#[test]
fn runtime_update_new_owner_work_supersedes_return_to_paused_intent() {
    let mut value = native();
    pause(&mut value);
    let lease = successor(&value, MajorOpKind::ReviveSandbox);
    value.begin_revive(NOW.into(), lease.clone()).unwrap();
    value.lifecycle.interruption = Some(SandboxInterruption {
        cause: SandboxInterruptionCause::RuntimeUnavailable,
        detected_at: NOW.into(),
        memory_limit_mib: value.profile.content.memory_mib,
    });
    value.lifecycle.home_recovery.as_mut().unwrap().resume_pause = Some(SandboxRecoveryPause {
        notice: value.lifecycle.paused_notice.clone(),
    });
    assert!(value.cancel_recovery_pause(NOW).unwrap());
    assert_eq!(value.in_flight_operation(), Some(&lease));
    provision(&mut value);
    finish(&mut value);
    assert_eq!(value.status, SandboxStatus::Active);
}

#[test]
fn runtime_update_failure_retries_same_exact_phase_and_old_pinned_target() {
    let mut value = native();
    admit(&mut value);
    let original = fail_update(&mut value);
    assert_eq!(value.status, SandboxStatus::Rotating);
    assert_eq!(
        value.admitted_runtime_update_target(),
        Some(image('b').as_str())
    );
    let parked = value.clone();
    assert!(value
        .request_runtime_update(image('b'), false, NOW.into())
        .is_err());
    assert_eq!(value, parked);
    let successor = original
        .take_over("new-holder".into(), original.lease_until_ms)
        .unwrap();
    assert_eq!(successor.phase, original.phase);
    assert_eq!(successor.op_id, original.op_id);
    assert_eq!(successor.deadline_at_ms, original.deadline_at_ms);
    assert_eq!(successor.originating_fence(), original.originating_fence());
    assert!(successor.op_fence > original.op_fence);
}

#[test]
fn runtime_update_process_loss_retains_same_home_and_explicit_target() {
    let mut value = native();
    admit(&mut value);
    let home = value.lifecycle.home.clone();
    let binding = value.runtime.clone();
    let lease = value.in_flight_operation().unwrap().clone();
    value.recover_runtime_loss(&[], true, NOW.into()).unwrap();
    assert_readback(&value);
    assert_eq!(value.lifecycle.home, home);
    assert_eq!(
        value.lifecycle.suspended_runtime.as_deref(),
        binding.as_ref()
    );
    assert!(value.runtime.is_none());
    let recovery = value.in_flight_operation().unwrap();
    assert_eq!(recovery.op_kind, lease.op_kind);
    assert_eq!(recovery.op_id, lease.op_id);
    assert_eq!(recovery.originating_fence(), lease.originating_fence());
    assert_eq!(recovery.deadline_at_ms, lease.deadline_at_ms);
    assert!(recovery.op_fence > lease.op_fence);
    assert_eq!(
        value.admitted_runtime_update_target(),
        Some(image('b').as_str())
    );
    assert!(value
        .runtime_update_request()
        .unwrap()
        .completed_at
        .is_none());
}

#[test]
fn parked_runtime_update_can_retire_without_retrying_or_releasing_home() {
    let mut value = native();
    admit(&mut value);
    let old = fail_update(&mut value);
    let parked = value.clone();
    let retirement = successor(&value, MajorOpKind::RetireSandbox);
    value
        .begin_retirement(NOW.into(), retirement.clone())
        .unwrap();
    value.validate().unwrap();
    assert_eq!(value.status, SandboxStatus::Retiring);
    assert_eq!(value.in_flight_operation(), Some(&retirement));
    assert_ne!(retirement.op_id, old.op_id);
    assert!(retirement.op_fence > old.op_fence);
    assert!(value.work.lease.is_none());
    assert!(value.admitted_runtime_update_target().is_none());
    assert!(!value.retirement_released_owner_slot());
    assert_eq!(value.lifecycle.home, parked.lifecycle.home);
    assert_eq!(value.runtime, parked.runtime);
    assert_eq!(
        value.lifecycle.suspended_runtime,
        parked.lifecycle.suspended_runtime
    );
    assert_eq!(
        value.runtime_update_request(),
        parked.runtime_update_request()
    );
    assert_eq!(value.revision, parked.revision + 1);
}

#[test]
fn runtime_update_on_resume_runs_original_then_target_on_the_original_home() {
    let mut value = native();
    pause(&mut value);
    let original = value.clone();
    let revive = successor(&value, MajorOpKind::ReviveSandbox);
    value
        .begin_revive_with_followup_update(image('b'), NOW.into(), revive.clone())
        .unwrap();
    assert_eq!(value.pending_followup_update(), Some(image('b').as_str()));
    assert!(value.admitted_runtime_update_target().is_none());
    provision(&mut value);
    assert_eq!(
        value.runtime.as_ref().unwrap().runtime_version,
        original.retained_runtime_binding().unwrap().runtime_version
    );
    finish(&mut value);
    assert_eq!(value.status, SandboxStatus::Active);
    admit(&mut value);
    let update = value.in_flight_operation().unwrap();
    assert_eq!(update.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_ne!(update.op_id, revive.op_id);
    assert!(update.op_fence > revive.op_fence);
    assert!(value.pending_followup_update().is_none());
    assert_eq!(
        value.lifecycle.rollback_image.as_deref(),
        original
            .retained_runtime_binding()
            .map(|runtime| runtime.runtime_version.as_str())
    );
    provision(&mut value);
    finish(&mut value);
    assert_eq!(value.status, SandboxStatus::Active);
    assert_eq!(value.lifecycle.home, original.lifecycle.home);
    assert_eq!(
        value.runtime.as_ref().unwrap().runtime_id,
        original.retained_runtime_binding().unwrap().runtime_id
    );
    assert_eq!(value.runtime.as_ref().unwrap().runtime_version, image('b'));
    assert!(value
        .runtime_update_request()
        .unwrap()
        .completed_at
        .is_some());
}

#[test]
fn runtime_update_on_resume_failure_retries_exact_phase_after_deploy_changes() {
    let mut value = native();
    pause(&mut value);
    let revive = successor(&value, MajorOpKind::ReviveSandbox);
    value
        .begin_revive_with_followup_update(image('b'), NOW.into(), revive)
        .unwrap();
    provision(&mut value);
    finish(&mut value);
    admit(&mut value);
    let rollback = fail_update(&mut value);
    assert!(value
        .request_runtime_update(image('c'), false, NOW.into())
        .is_err());
    assert!(value
        .request_runtime_update(image('b'), false, NOW.into())
        .is_err());
    assert_eq!(value.in_flight_operation(), Some(&rollback));
    assert_readback(&value);
    assert_eq!(
        value.admitted_runtime_update_target(),
        Some(image('b').as_str())
    );
    assert_eq!(
        value.lifecycle.rollback_image.as_deref(),
        value
            .runtime
            .as_ref()
            .map(|runtime| runtime.runtime_version.as_str())
    );
}

#[test]
fn only_a_started_and_open_update_in_its_rotation_changes_the_image() {
    let mut value = native();
    assert_eq!(value.admitted_runtime_update_target(), None);
    admit(&mut value);
    let target = image('b');
    assert_eq!(
        value.admitted_runtime_update_target(),
        Some(target.as_str())
    );
    fn request(value: &mut Sandbox) -> &mut SandboxRuntimeUpdateRequest {
        let update = value.lifecycle.runtime_update.as_mut().unwrap();
        update.request.as_mut().unwrap()
    }
    let changes: [(&str, fn(&mut Sandbox)); 7] = [
        ("status", |value| value.status = SandboxStatus::Active),
        ("no operation", |value| value.hydrate_operation_lease(None)),
        ("another operation", |value| {
            let mut lease = value.operation_lease().unwrap().clone();
            lease.op_kind = MajorOpKind::PauseSandbox;
            value.hydrate_operation_lease(Some(lease));
        }),
        ("no request", |value| {
            value.lifecycle.runtime_update.as_mut().unwrap().request = None;
        }),
        ("not started", |value| request(value).started_at = None),
        ("completed", |value| {
            request(value).completed_at = Some(NOW.into());
        }),
        ("failed", |value| {
            request(value).failed_at = Some(NOW.into());
        }),
    ];
    for (name, change) in changes {
        let mut changed = value.clone();
        change(&mut changed);
        assert_eq!(changed.admitted_runtime_update_target(), None, "{name}");
    }
}

#[test]
fn an_image_names_its_lane_only_when_it_is_managed() {
    use crate::released_runtime::ReleasedLane::{Agent, Machine};
    use SandboxRuntimeImageOrigin::{ManagedDesktop, ManagedMachine, UserSelected};
    for (origin, named, lane) in [
        (None, false, Some(Agent)),
        (None, true, None),
        (Some(ManagedDesktop), false, Some(Agent)),
        (Some(ManagedDesktop), true, Some(Agent)),
        (Some(ManagedMachine), false, Some(Machine)),
        (Some(ManagedMachine), true, Some(Machine)),
        (Some(UserSelected), false, None),
        (Some(UserSelected), true, None),
    ] {
        let mut value = native();
        value.lifecycle.runtime_image_origin = origin;
        value.profile.content.runtime_image = named.then(|| image('a'));
        assert_eq!(value.managed_runtime_lane(), lane, "{origin:?} {named}");
    }
}
