use super::test_support::*;
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::lifecycle_test_support::NOW;
use crate::sandbox::lifecycle_tests::lease;
use crate::sandbox::*;

#[test]
fn custom_runtime_retains_source_until_verified_publication_across_restart() {
    let mut value = custom();
    let original = value.clone();
    let legacy_record = serde_json::to_value(&original).unwrap();
    assert!(legacy_record["lifecycle"].get("custom_runtime").is_none());
    assert_eq!(
        serde_json::from_value::<Sandbox>(legacy_record).unwrap(),
        original
    );
    let command = queue(&mut value, 'b', "migration-1");
    assert_eq!(
        value.effective_custom_runtime_image(),
        Some(image('a').as_str())
    );
    assert_eq!(
        value.custom_runtime_image_for_binding().unwrap(),
        Some(image('a').as_str())
    );
    assert!(!value
        .request_custom_runtime_migration(command.clone(), &image('b'), NOW.into())
        .unwrap());
    admit(&mut value, 'b');
    suspend(&mut value);
    let pending_record = serde_json::to_value(&value).unwrap();
    value = serde_json::from_value(pending_record).unwrap();
    value.validate().unwrap();
    assert_eq!(
        value.custom_runtime_image_for_binding().unwrap(),
        Some(image('a').as_str())
    );
    provision(&mut value, 'b');
    assert_eq!(
        value.effective_custom_runtime_image(),
        Some(image('a').as_str())
    );
    assert_eq!(
        value.custom_runtime_image_for_binding().unwrap(),
        Some(image('b').as_str())
    );
    assert_eq!(value.profile, original.profile);
    assert_eq!(value.lifecycle.home, original.lifecycle.home);
    finish(&mut value);
    assert_eq!(value.status, SandboxStatus::Active);
    assert_eq!(
        value.effective_custom_runtime_image(),
        Some(image('b').as_str())
    );
    assert!(!value
        .request_custom_runtime_migration(command, &image('b'), NOW.into())
        .unwrap());
    assert_eq!(value.profile, original.profile);
    assert_eq!(value.lifecycle.home, original.lifecycle.home);
}

#[test]
fn custom_runtime_paused_migration_returns_to_pause_and_resumes_new_pin() {
    let mut value = custom();
    pause(&mut value);
    queue(&mut value, 'b', "migration-1");
    admit(&mut value, 'b');
    provision(&mut value, 'b');
    finish(&mut value);
    assert_eq!(value.status, SandboxStatus::Pausing);
    suspend(&mut value);
    step(&mut value, |v, f| {
        v.publish_lifecycle_paused(HOLDER, f, NOW.into())
    });
    let revive = lease(
        value.operation_lease(),
        "revive-custom-runtime",
        MajorOpKind::ReviveSandbox,
        NOW,
    );
    value
        .begin_revive(SandboxReviveCause::ExplicitRequest, NOW.into(), revive)
        .unwrap();
    assert_eq!(value.admitted_runtime_update_target(), None);
    assert!(value.pending_followup_update().is_none());
    crate::sandbox::runtime_update_lifecycle_tests::provision(&mut value);
    value.lifecycle.cancel_operation();
    value
        .transition(SandboxStatus::Active, NOW.into(), None)
        .unwrap();
    value.validate().unwrap();
    assert_eq!(
        value.effective_custom_runtime_image(),
        Some(image('b').as_str())
    );
    assert_eq!(value.runtime.as_ref().unwrap().runtime_version, image('b'));
}

#[test]
fn custom_runtime_second_migration_uses_new_effective_source_and_original_lineage() {
    let mut value = custom();
    let origin = SandboxCustomRuntimeOrigin::capture(&value).unwrap();
    queue(&mut value, 'b', "migration-1");
    admit(&mut value, 'b');
    suspend(&mut value);
    provision(&mut value, 'b');
    finish(&mut value);
    let second = queue(&mut value, 'c', "migration-2");
    assert_eq!(second.expected_image, image('b'));
    assert_eq!(second.origin, origin);
    admit(&mut value, 'c');
    suspend(&mut value);
    provision(&mut value, 'c');
    finish(&mut value);
    assert_eq!(
        value.effective_custom_runtime_image(),
        Some(image('c').as_str())
    );
    assert_eq!(SandboxCustomRuntimeOrigin::capture(&value).unwrap(), origin);
}

#[test]
fn custom_runtime_failed_update_requeues_exact_request_after_rollback() {
    let mut value = custom();
    let command = queue(&mut value, 'b', "migration-1");
    admit(&mut value, 'b');
    suspend(&mut value);
    let update = value.in_flight_operation().unwrap().clone();
    value
        .park_failed_runtime_update(
            TypedFailure {
                class: "runtime_update_failed".into(),
                detail: "fixture".into(),
            },
            &update,
            NOW.into(),
        )
        .unwrap();
    let parked = value.clone();
    assert!(value
        .request_custom_runtime_migration(command.clone(), &image('c'), NOW.into())
        .is_err());
    assert!(value
        .request_runtime_update(image('b'), false, NOW.into())
        .is_err());
    assert!(value
        .request_custom_runtime_migration(command.clone(), &image('b'), NOW.into())
        .is_err());
    assert_eq!(value, parked);
    let rollback = value.in_flight_operation().unwrap();
    assert_eq!(rollback.phase, OpExecPhase::FencingRollback);
    assert_eq!(rollback.op_id, update.op_id);
    assert_eq!(rollback.op_fence, update.op_fence);
    assert_eq!(rollback.deadline_at_ms, update.deadline_at_ms);

    // A retry can queue the same pinned request after rollback restores the source.
    value.runtime = value
        .lifecycle
        .suspended_runtime
        .take()
        .map(|binding| *binding);
    value.lifecycle.cancel_operation();
    value
        .transition(SandboxStatus::Active, NOW.into(), None)
        .unwrap();
    assert!(value
        .request_custom_runtime_migration(command.clone(), &image('b'), NOW.into())
        .unwrap());
    let retry = value.runtime_update_request().unwrap();
    assert_eq!(retry.target_version, command.target_image);
    assert!(retry.started_at.is_none());
    assert!(retry.failure.is_none());
    assert_eq!(
        value.lifecycle.custom_runtime.as_ref().unwrap().migration,
        command
    );
    assert_eq!(
        value.effective_custom_runtime_image(),
        Some(image('a').as_str())
    );
}

#[test]
fn custom_runtime_runtime_loss_keeps_exact_target_without_early_pin_publication() {
    let mut value = custom();
    queue(&mut value, 'b', "migration-1");
    admit(&mut value, 'b');
    value.recover_runtime_loss(&[], true, NOW.into()).unwrap();
    assert_eq!(
        value.effective_custom_runtime_image(),
        Some(image('a').as_str())
    );
    assert_eq!(
        value.admitted_runtime_update_target(),
        Some(image('b').as_str())
    );
    provision(&mut value, 'b');
    finish(&mut value);
    assert_eq!(
        value.effective_custom_runtime_image(),
        Some(image('b').as_str())
    );
}

#[test]
fn custom_runtime_pending_successor_remains_readable_for_supported_retirement() {
    for bound in [false, true] {
        let mut value = custom();
        queue(&mut value, 'b', "migration-1");
        admit(&mut value, 'b');
        if bound {
            suspend(&mut value);
            provision(&mut value, 'b');
        }
        let authority = value.lifecycle.custom_runtime.clone();
        let custody = lease(
            value.operation_lease(),
            "retire-custom-runtime",
            MajorOpKind::RetireSandbox,
            NOW,
        );
        value.begin_retirement(NOW.into(), custody).unwrap();
        value.validate().unwrap();
        assert_eq!(value.lifecycle.custom_runtime, authority);
        assert_eq!(
            value.custom_runtime_image_for_binding().unwrap(),
            Some(image(if bound { 'b' } else { 'a' }).as_str())
        );
        assert_eq!(
            value.effective_custom_runtime_image(),
            Some(image('a').as_str())
        );
        assert!(value
            .request_custom_runtime_migration(
                request(&value, 'c', "migration-2"),
                &image('c'),
                NOW.into()
            )
            .is_err());
    }
}
