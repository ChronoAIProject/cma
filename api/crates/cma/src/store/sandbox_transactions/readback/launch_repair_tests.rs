use super::*;
use crate::store::sandbox_mongo_integration_tests::{native_home_fixture::native_home, sandbox};
use layer2_core::sandbox::RuntimeBinding;

#[test]
fn launch_repair_reserves_epoch_one_only_without_a_numbered_predecessor() {
    for missing in [None, Some(&Bson::Null)] {
        assert_eq!(launch_repair_epoch(missing, false).unwrap(), 1);
        assert!(launch_repair_epoch(missing, true).is_err());
    }
    assert_eq!(launch_repair_epoch(Some(&Bson::Int32(7)), true).unwrap(), 8);
    assert_eq!(launch_repair_epoch(Some(&Bson::Int64(7)), true).unwrap(), 8);
    assert!(launch_repair_epoch(Some(&Bson::Int64(i64::MAX)), true).is_err());
    assert!(launch_repair_epoch(Some(&Bson::Int64(0)), true).is_err());
}

#[test]
fn launch_repair_rejects_an_incomplete_or_foreign_controller() {
    let allocation_id = "sbx-fixture";
    let expected = ProviderObjectVersion {
        uid: "controller".into(),
        resource_version: "9".into(),
    };
    let row = |id: &str, controller: &ProviderObjectVersion| {
        doc! { "op_quiescence_target": {
            "kind": "allocation", "allocation_id": id, "claim": Bson::Null,
            "controller": bson::serialize_to_document(controller).unwrap(),
        } }
    };
    assert_eq!(
        launch_repair_controller(&row(allocation_id, &expected), allocation_id, None).unwrap(),
        Some(expected.clone())
    );
    assert_eq!(
        launch_repair_controller(&doc! {}, allocation_id, None).unwrap(),
        None
    );
    assert!(launch_repair_controller(&row("foreign", &expected), allocation_id, None).is_err());
    for incomplete in [
        ProviderObjectVersion {
            uid: String::new(),
            ..expected.clone()
        },
        ProviderObjectVersion {
            resource_version: String::new(),
            ..expected.clone()
        },
    ] {
        assert!(
            launch_repair_controller(&row(allocation_id, &incomplete), allocation_id, None)
                .is_err()
        );
    }
}

#[test]
fn launch_repair_requires_the_native_claim_receipt_and_generation_to_agree() {
    let mut model = sandbox("sbx_fixture_repair");
    model.runtime = Some(RuntimeBinding {
        runtime_id: "runtime".into(),
        runtime_version: "image".into(),
        bound_at: "2026-09-05T00:00:00Z".into(),
        provision_generation: Some(1),
        boot_id: Some("a".repeat(32)),
    });
    model.lifecycle.home = Some(Box::new(native_home(&model.id)));
    assert!(matches!(launch_repair_target(&doc! {}, &model).unwrap(),
        QuiescenceTarget::Allocation { claim: Some(ref claim), .. } if claim.uid == "claim-uid"));
    let mut wrong_generation = model.clone();
    wrong_generation
        .runtime
        .as_mut()
        .unwrap()
        .provision_generation = Some(2);
    assert!(launch_repair_target(&doc! {}, &wrong_generation).is_err());
    let mut wrong_claim = model;
    let home = wrong_claim.lifecycle.home.as_mut().unwrap();
    home.native_pool
        .as_mut()
        .unwrap()
        .claim
        .as_mut()
        .unwrap()
        .uid = "foreign".into();
    assert!(launch_repair_target(&doc! {}, &wrong_claim).is_err());
}

#[test]
fn bootstrap_workspace_pin_keeps_exact_historical_and_receiver_sized_ids() {
    let keys = DeterministicKeyTree::new("sandbox-one", "create-one", 1);
    let other = DeterministicKeyTree::new("sandbox-two", "create-two", 1);
    for index in [0, 2] {
        let current = keys.bootstrap_workspace_id(index);
        let historical = legacy_workspace_id(&keys, index);
        assert_eq!(current.as_str().len(), 64);
        assert_eq!(historical.as_str().len(), 68);
        assert!(matches_workspace_pin(&current, &keys, index));
        assert!(matches_workspace_pin(&historical, &keys, index));
        assert!(!matches_workspace_pin(&current, &other, index));
        assert!(!matches_workspace_pin(&historical, &keys, index + 1));
    }
}
