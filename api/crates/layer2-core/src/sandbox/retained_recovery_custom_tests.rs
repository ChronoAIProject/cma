use super::*;
use crate::sandbox::custom_runtime::test_support::{admit, finish, provision, queue, suspend};

fn readback(sandbox: &mut Sandbox) {
    let mut decoded: Sandbox =
        serde_json::from_slice(&serde_json::to_vec(sandbox).unwrap()).unwrap();
    decoded.hydrate_operation_lease(sandbox.operation_lease().cloned());
    decoded
        .lifecycle
        .rollback_image
        .clone_from(&sandbox.lifecycle.rollback_image);
    decoded.validate().unwrap();
    assert_eq!(&decoded, sandbox);
    *sandbox = decoded;
}

fn migrated() -> RetainedRecoverySnapshot {
    let mut snapshot = snapshot();
    let sandbox = &mut snapshot.sandbox;
    sandbox.status = SandboxStatus::Active;
    sandbox.failure = None;
    let original = sandbox.runtime.as_ref().unwrap().clone();
    let home = sandbox.lifecycle.home.clone();
    sandbox.profile.content.runtime_image = Some(original.runtime_version.clone());
    sandbox.profile.digest = crate::profiles::content_digest(&sandbox.profile.content).unwrap();
    let profile = sandbox.profile.clone();

    queue(sandbox, 'b', "custom-recovery");
    admit(sandbox, 'b');
    let update = sandbox.in_flight_operation().unwrap().clone();
    assert_eq!(update.op_kind, MajorOpKind::UpdateSandboxImage);
    readback(sandbox);
    suspend(sandbox);
    readback(sandbox);
    provision(sandbox, 'b');
    readback(sandbox);
    let replacement = sandbox.runtime.as_ref().unwrap().clone();
    assert_eq!(replacement.runtime_id, original.runtime_id);
    assert_ne!(replacement.boot_id, original.boot_id);
    assert_eq!(replacement.provision_generation, Some(2));
    assert_eq!(sandbox.lifecycle.home, home);
    assert_eq!(sandbox.in_flight_operation(), Some(&update));
    assert_eq!(
        sandbox.effective_custom_runtime_image(),
        Some(original.runtime_version.as_str())
    );
    finish(sandbox);
    readback(sandbox);
    assert_eq!(sandbox.profile, profile);
    assert_eq!(
        sandbox.effective_custom_runtime_image(),
        Some(replacement.runtime_version.as_str())
    );
    assert_eq!(sandbox.operation_lease(), Some(&update));
    assert!(sandbox.in_flight_operation().is_none());

    sandbox
        .transition(
            SandboxStatus::Failed,
            NOW.into(),
            Some(TypedFailure {
                class: "restore_failed".into(),
                detail: "runtime process stopped".into(),
            }),
        )
        .unwrap();
    sandbox.work = SandboxWorkState::settled(NOW.into());
    snapshot.agents[0].conversation.runtime_generation = replacement.provision_generation;
    snapshot
}

#[test]
fn retained_recovery_uses_completed_custom_pin_without_rewriting_saved_profile() {
    let held = migrated();
    let before = held.clone();
    let source = held.source().unwrap();
    assert_eq!(
        Some(source.binding.runtime_version.as_str()),
        held.sandbox.effective_custom_runtime_image()
    );
    assert_ne!(
        held.sandbox.profile.content.runtime_image.as_deref(),
        held.sandbox.effective_custom_runtime_image()
    );
    assert!(!held.sandbox.supports_retained_runtime_update());
    assert_eq!(held, before);
}

#[test]
fn retained_recovery_refuses_changed_custom_pin_or_unapproved_binding() {
    let held = migrated();
    for change_pin in [false, true] {
        let mut changed = held.clone();
        if change_pin {
            changed
                .sandbox
                .lifecycle
                .custom_runtime
                .as_mut()
                .unwrap()
                .effective_image = changed
                .sandbox
                .profile
                .content
                .runtime_image
                .clone()
                .unwrap();
        } else {
            changed.sandbox.runtime.as_mut().unwrap().runtime_version =
                format!("registry.example/runtime@sha256:{}", "d".repeat(64));
        }
        let before = changed.clone();
        assert!(changed.source().is_err());
        assert_eq!(changed, before);
    }
}
