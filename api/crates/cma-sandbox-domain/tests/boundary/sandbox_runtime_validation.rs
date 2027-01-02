use cma_sandbox_domain::{
    lease::{ActiveOpLease, MajorOpKind},
    runtime_binding::RuntimeBinding,
    sandbox_runtime_validation::*,
    status::SandboxStatus,
};

const STAMP: &str = "2027-01-02T00:00:00Z";
const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn binding() -> RuntimeBinding {
    RuntimeBinding {
        boot_id: None,
        runtime_id: "handle".into(),
        runtime_version: "image".into(),
        provision_generation: None,
        bound_at: STAMP.into(),
    }
}

#[test]
fn sandbox_runtime_requires_exact_text_and_boot() {
    let mut runtime = binding();
    assert_eq!(sandbox_boot_home(None), Ok(false));
    assert_eq!(sandbox_boot_home(Some(&runtime)), Ok(false));
    assert!(sandbox_runtime_binding(&runtime, STAMP));
    assert!(!sandbox_runtime_binding(&runtime, "2027-01-02T00:00:01Z"));
    runtime.runtime_id = " handle".into();
    assert!(!sandbox_runtime_binding(&runtime, STAMP));
    runtime.runtime_id = "han dle".into();
    assert!(sandbox_runtime_binding(&runtime, STAMP));
    runtime.boot_id = Some(DIGEST[..32].into());
    assert_eq!(sandbox_boot_home(Some(&runtime)), Err(()));
    runtime.provision_generation = Some(1);
    assert_eq!(sandbox_boot_home(Some(&runtime)), Ok(true));
    runtime.runtime_version = "image\u{9f}tag".into();
    assert!(!sandbox_runtime_binding(&runtime, STAMP));
}

#[test]
fn sandbox_generation_binds_original_revive_or_image_operation() {
    use MajorOpKind::*;
    let held = |kind| {
        ActiveOpLease::successor(None, "owner-key".into(), kind, "member".into(), 100).unwrap()
    };
    let reserved = |operation_id, generation| {
        Some(RuntimeReservation {
            operation_id,
            generation,
        })
    };
    let revive = held(ReviveSandbox);
    let revive = revive.observe();
    let rotation = held(UpdateSandboxImage);
    let rotation = rotation.observe();
    let pause = held(PauseSandbox);
    let pause = pause.observe();
    assert!(sandbox_generation(
        None,
        2,
        reserved("owner-key", 2),
        Some(&revive)
    ));
    assert!(sandbox_generation(
        None,
        2,
        reserved("owner-key", 2),
        Some(&rotation)
    ));
    assert!(!sandbox_generation(
        None,
        2,
        reserved("owner-key", 2),
        Some(&pause)
    ));
    assert!(!sandbox_generation(
        None,
        2,
        reserved("other-key", 2),
        Some(&revive)
    ));
    assert!(!sandbox_generation(
        None,
        2,
        reserved("owner-key", 1),
        Some(&revive)
    ));
    assert!(!sandbox_generation(
        None,
        0,
        reserved("owner-key", 0),
        Some(&revive)
    ));
    let mut runtime = binding();
    assert!(sandbox_generation(Some(&runtime), 0, None, None));
    runtime.provision_generation = Some(2);
    assert!(sandbox_generation(Some(&runtime), 2, None, None));
    assert!(!sandbox_generation(Some(&runtime), 1, None, None));
    assert!(!sandbox_generation(
        Some(&runtime),
        2,
        reserved("owner-key", 2),
        Some(&revive)
    ));
}

#[test]
fn sandbox_capture_keeps_exact_runtime_and_original_writer_hold() {
    let runtime = binding();
    let capture = |fence, expires_at| {
        Some(Capture {
            id: DIGEST,
            started_at: STAMP,
            epoch: 1,
            runtime: &runtime,
            next_fence: 3,
            ready_at: STAMP,
            lease: Some(CaptureLease {
                holder: "member",
                fence,
                expires_at,
            }),
        })
    };
    for status in [
        SandboxStatus::Active,
        SandboxStatus::Retiring,
        SandboxStatus::Failed,
    ] {
        assert!(sandbox_capture(status, Some(&runtime), capture(2, STAMP)));
    }
    assert!(sandbox_capture(SandboxStatus::Paused, None, None));
    assert!(!sandbox_capture(
        SandboxStatus::Paused,
        Some(&runtime),
        capture(2, STAMP)
    ));
    assert!(!sandbox_capture(
        SandboxStatus::Active,
        Some(&runtime),
        capture(3, STAMP)
    ));
    assert!(!sandbox_capture(
        SandboxStatus::Active,
        Some(&runtime),
        capture(2, "")
    ));
    assert!(!sandbox_capture(
        SandboxStatus::Active,
        None,
        capture(2, STAMP)
    ));
    let mut replacement = runtime.clone();
    replacement.bound_at = "2027-01-02T00:00:01Z".into();
    assert!(!sandbox_capture(
        SandboxStatus::Active,
        Some(&replacement),
        capture(2, STAMP)
    ));
}

#[test]
fn sandbox_generation_checks_boot_before_the_exact_home() {
    let mut runtime = binding();
    assert!(sandbox_runtime_generation::<()>(
        Some(&runtime),
        0,
        None,
        None,
        || panic!("legacy boot")
    ));
    runtime.boot_id = Some("short".into());
    assert!(!sandbox_runtime_generation::<()>(
        Some(&runtime),
        2,
        None,
        None,
        || panic!("malformed boot")
    ));
    runtime.boot_id = Some("a".repeat(32));
    runtime.provision_generation = Some(2);
    assert!(!sandbox_runtime_generation::<()>(
        Some(&runtime),
        2,
        None,
        None,
        || None
    ));
    assert!(sandbox_runtime_generation(
        Some(&runtime),
        2,
        None,
        None,
        || Some("original")
    ));
    assert!(!sandbox_runtime_generation(
        Some(&runtime),
        1,
        None,
        None,
        || Some("original")
    ));
}
