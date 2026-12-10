use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_test_support::NOW;
use crate::sandbox::runtime_update_lifecycle_tests::successor;
use crate::sandbox::*;

pub(in crate::sandbox) fn image(digit: char) -> String {
    format!(
        "registry.example/runtime@sha256:{}",
        digit.to_string().repeat(64)
    )
}

pub(in crate::sandbox) fn custom() -> Sandbox {
    let mut sandbox = crate::sandbox::runtime_update_test_support::native();
    sandbox.profile.content.runtime_image = Some(image('a'));
    sandbox.profile.digest = crate::profiles::content_digest(&sandbox.profile.content).unwrap();
    sandbox.runtime.as_mut().unwrap().runtime_version = image('a');
    sandbox.validate().unwrap();
    sandbox
}

pub(in crate::sandbox) fn request(
    sandbox: &Sandbox,
    digit: char,
    key: &str,
) -> SandboxCustomRuntimeMigration {
    SandboxCustomRuntimeMigration {
        request_key: key.into(),
        expected_revision: sandbox.revision,
        expected_image: sandbox.effective_custom_runtime_image().unwrap().into(),
        target_image: image(digit),
        origin: SandboxCustomRuntimeOrigin::capture(sandbox).unwrap(),
    }
}

pub(in crate::sandbox) fn queue(
    sandbox: &mut Sandbox,
    digit: char,
    key: &str,
) -> SandboxCustomRuntimeMigration {
    let request = request(sandbox, digit, key);
    assert!(sandbox
        .request_custom_runtime_migration(request.clone(), &image(digit), NOW.into())
        .unwrap());
    request
}

pub(in crate::sandbox) fn admit(sandbox: &mut Sandbox, digit: char) {
    let operation = successor(sandbox, MajorOpKind::UpdateSandboxImage);
    sandbox
        .begin_image_rotation(image(digit), NOW.into(), operation.clone())
        .unwrap();
    assert_eq!(sandbox.in_flight_operation(), Some(&operation));
    assert_eq!(
        sandbox.admitted_runtime_update_target(),
        Some(image(digit).as_str())
    );
}

pub(in crate::sandbox) fn suspend(value: &mut Sandbox) {
    let operation = value.in_flight_operation().unwrap().clone();
    assert_eq!(operation.phase, OpExecPhase::Executing);
    assert!(matches!(
        operation.op_kind,
        MajorOpKind::PauseSandbox | MajorOpKind::UpdateSandboxImage
    ));
    let retained_home = value.retained_home_recovery().unwrap().clone();
    retained_home.validate_for(value).unwrap();
    let runtime = value.runtime.take().unwrap();
    assert_eq!(
        runtime.provision_generation,
        Some(retained_home.source_generation)
    );
    value.lifecycle.suspended_runtime = Some(Box::new(runtime));
    assert_eq!(value.in_flight_operation(), Some(&operation));
}

pub(in crate::sandbox) fn pause(value: &mut Sandbox) {
    crate::sandbox::runtime_update_lifecycle_tests::pause(value);
}

pub(in crate::sandbox) fn provision(value: &mut Sandbox, digit: char) {
    let operation = value.in_flight_operation().unwrap().clone();
    assert_eq!(operation.phase, OpExecPhase::Executing);
    match operation.op_kind {
        MajorOpKind::ReviveSandbox => {
            let home = value.retained_home_recovery().unwrap();
            value.verify_revive_home(home, &operation).unwrap();
        }
        MajorOpKind::UpdateSandboxImage => {
            assert_eq!(
                value.admitted_runtime_update_target(),
                Some(image(digit).as_str())
            );
        }
        _ => panic!("expected numbered Revive or manual image update"),
    }
    crate::sandbox::runtime_update_lifecycle_tests::provision(value);
    assert_eq!(
        value.runtime.as_ref().unwrap().runtime_version,
        image(digit)
    );
}

pub(in crate::sandbox) fn finish(value: &mut Sandbox) {
    let lease = value.in_flight_operation().unwrap().clone();
    assert_eq!(lease.phase, OpExecPhase::Executing);
    let mut next = value.clone();
    if lease.op_kind == MajorOpKind::UpdateSandboxImage {
        next.complete_runtime_update_publication(NOW).unwrap();
        next.lifecycle.rollback_image = None;
    } else {
        assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    }
    next.lifecycle.home_recovery = None;
    next.lifecycle.paused_notice = None;
    next.transition(SandboxStatus::Active, NOW.into(), None)
        .unwrap();
    next.validate().unwrap();
    assert_eq!(next.operation_lease(), Some(&lease));
    assert!(next.in_flight_operation().is_none());
    *value = next;
}
