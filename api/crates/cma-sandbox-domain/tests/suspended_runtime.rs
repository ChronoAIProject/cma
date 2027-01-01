mod sandbox_support;

use cma_sandbox_domain::lifecycle::{ActiveOpLease, MajorOpKind};
use cma_sandbox_domain::runtime_update_records::{
    SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState,
};
use cma_sandbox_domain::status::SandboxStatus;
use cma_sandbox_domain::SandboxModelError;
use sandbox_support::{sandbox, UPDATED};

const REFUSED: Result<(), SandboxModelError> = Err(SandboxModelError::InvalidValue {
    field: "sandbox.lifecycle.execution",
});

#[test]
fn suspended_runtime_requires_exclusive_binding_and_retained_home() {
    use SandboxStatus::*;

    let mut value = sandbox();
    assert_eq!(value.validate_suspended_runtime(), Ok(()));
    value.lifecycle.suspended_runtime = value.runtime.clone().map(Box::new);
    assert_eq!(value.validate_suspended_runtime(), REFUSED);
    value.runtime = None;

    for (status, expected) in [
        (Provisioning, REFUSED),
        (Active, REFUSED),
        (Pausing, REFUSED),
        (Paused, Ok(())),
        (Reviving, Ok(())),
        (Rotating, Ok(())),
        (Retiring, Ok(())),
        (Failed, Ok(())),
        (Retired, REFUSED),
    ] {
        value.status = status;
        assert_eq!(value.validate_suspended_runtime(), expected, "{status:?}");
    }
    value.status = Paused;
    for generation in [None, Some(0), Some(2), Some(1)] {
        value
            .lifecycle
            .suspended_runtime
            .as_mut()
            .unwrap()
            .provision_generation = generation;
        let expected = if generation == Some(1) {
            Ok(())
        } else {
            REFUSED
        };
        assert_eq!(
            value.validate_suspended_runtime(),
            expected,
            "{generation:?}"
        );
    }
    let mut invalid_stamp = value.clone();
    invalid_stamp
        .lifecycle
        .suspended_runtime
        .as_mut()
        .unwrap()
        .bound_at = "yesterday".into();
    assert_eq!(invalid_stamp.validate_suspended_runtime(), REFUSED);

    let home = value.lifecycle.home.take().unwrap();
    assert_eq!(value.validate_suspended_runtime(), REFUSED);
    value.lifecycle.home = Some(home.clone());
    value.lifecycle.home.as_mut().unwrap().released = true;
    assert_eq!(value.validate_suspended_runtime(), REFUSED);
    value.lifecycle.home = Some(home);
    value.lifecycle.home.as_mut().unwrap().receipt = None;
    assert_eq!(value.validate_suspended_runtime(), REFUSED);
}

#[test]
fn resumed_runtime_preserves_handle_and_admitted_image_and_advances_process() {
    let mut value = sandbox();
    let mut previous = value.runtime.take().unwrap();
    previous.boot_id = Some("1".repeat(32));
    assert_eq!(value.validate_resumed_binding(&previous), Ok(()));
    value.lifecycle.suspended_runtime = Some(Box::new(previous.clone()));
    let mut proposed = previous.clone();
    proposed.boot_id = Some("2".repeat(32));
    proposed.provision_generation = Some(2);
    assert_eq!(value.validate_resumed_binding(&proposed), Ok(()));

    let mut bad = proposed.clone();
    bad.runtime_id = "foreign".into();
    assert_eq!(value.validate_resumed_binding(&bad), REFUSED);
    for generation in [None, Some(0), Some(1)] {
        let mut bad = proposed.clone();
        bad.provision_generation = generation;
        assert_eq!(value.validate_resumed_binding(&bad), REFUSED);
    }
    for boot in [None, previous.boot_id] {
        let mut bad = proposed.clone();
        bad.boot_id = boot;
        assert_eq!(value.validate_resumed_binding(&bad), REFUSED);
    }
    value
        .lifecycle
        .suspended_runtime
        .as_mut()
        .unwrap()
        .provision_generation = None;
    let mut first = proposed.clone();
    first.provision_generation = None;
    assert_eq!(value.validate_resumed_binding(&first), REFUSED);
    first.provision_generation = Some(0);
    assert_eq!(value.validate_resumed_binding(&first), Ok(()));

    value.status = SandboxStatus::Rotating;
    value.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: UPDATED.into(),
        observed_version: "image-1".into(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: "image-2".into(),
            requested_at: UPDATED.into(),
            automatic: false,
            started_at: Some(UPDATED.into()),
            completed_at: None,
            failed_at: None,
            failure: None,
            retained_transition: None,
        }),
    });
    let old_image = proposed.clone();
    proposed.runtime_version = "image-2".into();
    assert_eq!(value.validate_resumed_binding(&old_image), Ok(()));
    assert_eq!(value.validate_resumed_binding(&proposed), REFUSED);
    value.hydrate_operation_lease(Some(
        ActiveOpLease::successor(
            None,
            "rotate".into(),
            MajorOpKind::UpdateSandboxImage,
            "worker".into(),
            1_767_322_800_000,
        )
        .unwrap(),
    ));
    assert_eq!(value.admitted_runtime_update_target(), Some("image-2"));
    assert_eq!(value.validate_resumed_binding(&proposed), Ok(()));
    assert_eq!(value.validate_resumed_binding(&old_image), REFUSED);
}

#[test]
fn suspension_publication_requires_live_pause_custody_and_keeps_exact_runtime() {
    let mut pausing = sandbox();
    let admitted_ms =
        i64::try_from(cma_types::seconds_from_rfc3339(UPDATED).unwrap()).unwrap() * 1_000;
    let lease = ActiveOpLease::successor(
        None,
        "pause".into(),
        MajorOpKind::PauseSandbox,
        "worker".into(),
        admitted_ms,
    )
    .unwrap();
    pausing
        .begin_pause(UPDATED.into(), None, lease.clone())
        .unwrap();
    for (holder, fence, at) in [
        ("foreign", lease.op_fence, UPDATED),
        ("worker", lease.op_fence + 1, UPDATED),
        ("worker", lease.op_fence, "bad timestamp"),
        ("worker", lease.op_fence, "2026-01-02T03:04:10Z"),
    ] {
        let mut candidate = pausing.clone();
        assert_eq!(
            candidate.complete_lifecycle_runtime_suspension(holder, fence, at.into()),
            REFUSED
        );
        assert_eq!(candidate, pausing);
    }
    let mut at_deadline = pausing.clone();
    let mut longer_lease = lease.clone();
    longer_lease.deadline_at_ms = admitted_ms + 5_000;
    longer_lease.lease_until_ms = longer_lease.deadline_at_ms + 1_000;
    at_deadline.hydrate_operation_lease(Some(longer_lease));
    let original = at_deadline.clone();
    assert_eq!(
        at_deadline.complete_lifecycle_runtime_suspension(
            "worker",
            lease.op_fence,
            "2026-01-02T03:04:10Z".into()
        ),
        REFUSED
    );
    assert_eq!(at_deadline, original);

    let mut completed = pausing.clone();
    let before_expiry = "2026-01-02T03:04:09Z";
    completed
        .complete_lifecycle_runtime_suspension("worker", lease.op_fence, before_expiry.into())
        .unwrap();
    assert_eq!(completed.status, SandboxStatus::Paused);
    assert_eq!(
        completed.lifecycle.suspended_runtime.as_deref(),
        pausing.runtime.as_ref()
    );
    assert!(completed.runtime.is_none());
    assert_eq!(completed.lifecycle.home, pausing.lifecycle.home);
    assert_eq!(completed.operation_lease(), pausing.operation_lease());
    assert_eq!(completed.revision, pausing.revision + 1);
    assert_eq!(completed.updated_at, before_expiry);
}
