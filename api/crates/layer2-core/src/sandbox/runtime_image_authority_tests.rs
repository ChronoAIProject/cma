use super::*;
use crate::sandbox::lifecycle_test_support::sandbox;
use crate::sandbox::runtime_update_test_support::native;

fn image(digest_char: char) -> String {
    let digest = digest_char.to_string().repeat(64);
    format!("registry.example.test/runtime@sha256:{digest}")
}

fn draft() -> Sandbox {
    let mut sandbox = sandbox();
    sandbox.revision = 1;
    sandbox.status = SandboxStatus::Provisioning;
    sandbox.work.step = SandboxWorkStep::ProvisionRuntime;
    sandbox.runtime = None;
    sandbox
}

fn managed() -> RuntimeImageAuthorityOrigin {
    RuntimeImageAuthorityOrigin::Managed {
        lane: ReleasedLane::Agent,
    }
}

#[test]
fn assignment_survives_loss_of_the_process_binding_and_serialization() {
    let mut sandbox = draft();
    sandbox
        .record_assigned_runtime_image(image('a'), managed())
        .unwrap();
    sandbox
        .record_assigned_runtime_image(image('a'), managed())
        .unwrap();
    assert!(sandbox
        .record_assigned_runtime_image(image('b'), managed())
        .is_err());
    sandbox.lifecycle.runtime_generation_high_water = 2;
    sandbox.revision += 1;
    let persisted = serde_json::to_value(&sandbox).unwrap();
    let restored: Sandbox = serde_json::from_value(persisted).unwrap();
    restored.validate().unwrap();
    let authority = restored.runtime_image_authority().unwrap();
    assert_eq!(authority.image(), image('a'));
    assert_eq!(authority.origin(), managed());
    assert_eq!(
        authority.source(),
        RuntimeImageAuthoritySource::Assignment { revision: 1 }
    );
    assert!(restored.runtime.is_none());
}

#[test]
fn assignment_refuses_a_tag_or_a_different_prebound_image() {
    let mut sandbox = draft();
    assert!(sandbox
        .record_assigned_runtime_image("registry.example.test/runtime:latest".into(), managed())
        .is_err());
    sandbox.runtime = super::super::lifecycle_test_support::sandbox().runtime;
    sandbox.runtime.as_mut().unwrap().runtime_version = image('a');
    assert!(sandbox
        .record_assigned_runtime_image(image('b'), managed())
        .is_err());
    assert!(sandbox.runtime_image_authority().is_none());
}

#[test]
fn readers_accept_legacy_absence_and_reject_an_invalid_pin() {
    let legacy = serde_json::to_value(draft()).unwrap();
    assert!(legacy["lifecycle"].get("runtime_image_authority").is_none());
    let restored: Sandbox = serde_json::from_value(legacy.clone()).unwrap();
    assert!(restored.runtime_image_authority().is_none());

    let mut invalid = legacy;
    invalid["lifecycle"]["runtime_image_authority"] = serde_json::json!({
        "image": image('a'),
        "origin": {"type": "managed", "lane": "agent"},
        "source": {"type": "assignment", "revision": 2}
    });
    let restored: Sandbox = serde_json::from_value(invalid).unwrap();
    assert!(restored.validate().is_err());
}

#[test]
fn generic_successors_carry_the_pin_and_reject_erasure_or_replacement() {
    let mut current = draft();
    current
        .record_assigned_runtime_image(image('a'), managed())
        .unwrap();
    let mut next = current.clone();
    next.revision += 1;
    next.lifecycle.runtime_generation_high_water += 1;
    current
        .validate_runtime_generation_successor(&next)
        .unwrap();
    next.lifecycle
        .runtime_image_authority
        .as_mut()
        .unwrap()
        .image = image('b');
    assert!(current
        .validate_runtime_generation_successor(&next)
        .is_err());
    next.lifecycle.runtime_image_authority = None;
    assert!(current
        .validate_runtime_generation_successor(&next)
        .is_err());
}

#[test]
fn backfill_uses_settled_binding_instead_of_queued_target() {
    use crate::sandbox::lifecycle_test_support::NOW;

    let mut legacy = native();
    legacy.runtime.as_mut().unwrap().runtime_version = image('a');
    legacy
        .request_runtime_update(image('b'), false, NOW.into())
        .unwrap();
    let before = legacy.clone();
    legacy.backfill_runtime_image_authority().unwrap();
    let pin = legacy.runtime_image_authority().unwrap();
    assert_eq!(pin.image(), image('a'));
    assert_eq!(
        pin.origin(),
        RuntimeImageAuthorityOrigin::LegacyUnclassified
    );
    assert_eq!(
        pin.source(),
        RuntimeImageAuthoritySource::LegacyVerification {
            revision: before.revision + 1
        }
    );
    assert_eq!(
        legacy.runtime_update_request(),
        before.runtime_update_request()
    );
    assert_eq!(legacy.lifecycle.home, before.lifecycle.home);
    assert_eq!(legacy.runtime, before.runtime);
    assert!(legacy.backfill_runtime_image_authority().is_err());
}

#[test]
fn unverifiable_legacy_records_keep_their_original_evidence() {
    use crate::sandbox::lifecycle_test_support::NOW;
    use LegacyRuntimeImageReason::{
        ConflictingEvidence, InvalidEvidence, MissingEvidence, UnsettledEffect,
    };

    let mut missing = native();
    missing.runtime = None;
    let invalid = native();
    let mut conflicting = native();
    conflicting.lifecycle.suspended_runtime = conflicting.runtime.clone().map(Box::new);
    let mut unsettled = native();
    unsettled.begin_pause(NOW.into(), None).unwrap();

    for (mut sandbox, reason) in [
        (missing, MissingEvidence),
        (invalid, InvalidEvidence),
        (conflicting, ConflictingEvidence),
        (unsettled, UnsettledEffect),
    ] {
        assert_eq!(
            sandbox.resolve_runtime_image(),
            RuntimeImageResolution::Unverifiable(reason)
        );
        let before = sandbox.clone();
        assert!(sandbox.backfill_runtime_image_authority().is_err());
        assert_eq!(sandbox, before);
    }
}
