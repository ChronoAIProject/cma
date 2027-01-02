use super::rollback_parent_matches;
use layer2_core::sandbox::{RuntimeBinding, SandboxHome, SandboxOrigin};
use layer3_adapter::{HomeVolumeMode, HomeVolumePolicy};

#[test]
fn rollback_parent_keeps_owner_origin_revision_runtime_and_home() {
    let mut original =
        crate::store::sandbox_mongo_integration_tests::sandbox("sbx_rollback_fixture");
    original.origin = SandboxOrigin::Lifecycle {
        operation_id: "original".into(),
    };
    let home = SandboxHome::reserve(
        &original.id,
        HomeVolumePolicy {
            mode: HomeVolumeMode::LegacySnapshot,
            storage_class: "standard".into(),
            capacity_gib: 20,
            template_name: "fixture".into(),
            template_generation: "original".into(),
        },
    )
    .unwrap();
    original.lifecycle.home = Some(Box::new(home));
    original.runtime = Some(RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: "fixture-runtime".into(),
        runtime_version: "fixture-version".into(),
        provision_generation: Some(7),
        bound_at: "fixture-time".into(),
    });
    assert!(rollback_parent_matches(&original, &original.clone()));

    let mut changed = original.clone();
    changed.owner.0 = "other-owner".into();
    assert!(!rollback_parent_matches(&original, &changed));
    let mut changed = original.clone();
    changed.origin = SandboxOrigin::Trigger {
        launch_id: "original".into(),
    };
    assert!(!rollback_parent_matches(&original, &changed));
    let mut changed = original.clone();
    changed.revision += 1;
    assert!(!rollback_parent_matches(&original, &changed));
    let mut changed = original.clone();
    changed.runtime.as_mut().unwrap().bound_at = "other-time".into();
    assert!(!rollback_parent_matches(&original, &changed));
    let mut changed = original.clone();
    changed.lifecycle.home.as_mut().unwrap().released = true;
    assert!(!rollback_parent_matches(&original, &changed));
}
