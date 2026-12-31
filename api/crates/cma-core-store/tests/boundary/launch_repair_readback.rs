use cma_core_store::sandbox_transactions::launch_repair_readback::{
    launch_repair_epoch,
    rules::{launch_lineage, LaunchLineage},
};
use layer2_core::sandbox::SandboxStoreError;
use mongodb::bson::Bson;

#[test]
fn epoch_errors_distinguish_missing_invalid_and_exhausted() {
    assert_eq!(launch_repair_epoch(None, false).unwrap(), 1);
    for field in [
        None,
        Some(Bson::Null),
        Some(Bson::Int32(0)),
        Some(Bson::Int64(-1)),
    ] {
        assert!(matches!(
            launch_repair_epoch(field.as_ref(), true),
            Err(SandboxStoreError::Corrupt(message)) if message == "invalid Sandbox receiver epoch"
        ));
    }
    assert_eq!(launch_repair_epoch(Some(&Bson::Int32(7)), true).unwrap(), 8);
    assert_eq!(
        launch_repair_epoch(Some(&Bson::Int64(7)), false).unwrap(),
        8
    );
    assert!(matches!(
        launch_repair_epoch(Some(&Bson::Int64(i64::MAX)), false),
        Err(SandboxStoreError::Conflict)
    ));
}

#[test]
fn workspace_pin_requires_matching_lineage() {
    let original = ("create:sbx", 1);
    let later = ("repair:sbx", 5);
    assert!(matches!(
        launch_lineage(original, None, Some(original)),
        LaunchLineage::Reconstruct
    ));
    assert!(matches!(
        launch_lineage(original, None, Some(later)),
        LaunchLineage::StoredPinOnly
    ));
    assert!(matches!(
        launch_lineage(original, Some(original), Some(later)),
        LaunchLineage::Reconstruct
    ));
    assert!(matches!(
        launch_lineage(original, Some(("create:sbx", 2)), Some(later)),
        LaunchLineage::Refused
    ));
    assert!(matches!(
        launch_lineage(original, Some(original), None),
        LaunchLineage::Refused
    ));
}

#[test]
fn provider_custody_keeps_exact_generation_claim_and_controller() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::provider_rules::{
        launch_claim_identity, launch_controller_identity, LaunchClaimIdentity,
    };

    let claim = || LaunchClaimIdentity {
        name: "claim-a",
        uid: "u",
        sandbox: Some("sbx"),
    };
    let foreign = LaunchClaimIdentity {
        name: "claim-b",
        ..claim()
    };
    assert!(launch_claim_identity(Some(7), 7, &claim(), &claim(), "v"));
    assert!(!launch_claim_identity(Some(6), 7, &claim(), &claim(), "v"));
    assert!(!launch_claim_identity(Some(7), 7, &claim(), &foreign, "v"));
    assert!(!launch_claim_identity(
        Some(7),
        7,
        &claim(),
        &claim(),
        "\u{2003} \t"
    ));
    let before = Some(("u", "v"));
    assert!(launch_controller_identity(
        "alloc-a",
        "alloc-a",
        before,
        before,
        Some(("c", "v"))
    ));
    assert!(!launch_controller_identity(
        "alloc-a",
        "alloc-b",
        before,
        before,
        Some(("c", "v"))
    ));
    assert!(!launch_controller_identity(
        "alloc-a", "alloc-a", None, before, None
    ));
    assert!(!launch_controller_identity(
        "alloc-a",
        "alloc-a",
        before,
        None,
        Some(("", "v"))
    ));
}

#[test]
fn workspace_pins_preserve_id_index_and_count() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::rules::{
        launch_workspace_count_matches, launch_workspace_pin_matches,
    };

    assert!(launch_workspace_pin_matches((2, "new"), 2, "new", "old"));
    assert!(launch_workspace_pin_matches((2, "old"), 2, "new", "old"));
    assert!(!launch_workspace_pin_matches(
        (2, "foreign"),
        2,
        "new",
        "old"
    ));
    assert!(!launch_workspace_pin_matches((1, "new"), 2, "new", "old"));
    assert!(launch_workspace_count_matches(None, 2));
    assert!(launch_workspace_count_matches(Some(2), 2));
    assert!(!launch_workspace_count_matches(Some(1), 2));
    assert!(!launch_workspace_count_matches(Some(3), 2));
}

#[test]
fn default_workspace_uses_the_exact_pin_source() {
    use cma_core_store::sandbox_transactions::launch_repair_readback::rules::{
        launch_default_pin, launch_workspace_action, LaunchPinSource, LaunchWorkspaceAction,
    };

    assert!(matches!(
        launch_workspace_action(0),
        LaunchWorkspaceAction::Default
    ));
    assert!(matches!(
        launch_workspace_action(4),
        LaunchWorkspaceAction::Profile(4)
    ));
    assert!(matches!(
        launch_default_pin(LaunchLineage::Reconstruct, Some(&9), Some(&17)),
        LaunchPinSource::Stored(&9)
    ));
    assert!(matches!(
        launch_default_pin::<u64, u64>(LaunchLineage::Reconstruct, None, Some(&17)),
        LaunchPinSource::Reconstruct(&17)
    ));
    assert!(matches!(
        launch_default_pin::<u64, u64>(LaunchLineage::StoredPinOnly, None, Some(&17)),
        LaunchPinSource::Refused
    ));
    assert!(matches!(
        launch_default_pin(LaunchLineage::Refused, Some(&9), Some(&17)),
        LaunchPinSource::Refused
    ));
}
