use super::*;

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
fn bootstrap_workspace_pin_keeps_exact_historical_and_receiver_sized_ids() {
    let keys = DeterministicKeyTree::new("sandbox-one", "create-one", 1);
    let other = DeterministicKeyTree::new("sandbox-two", "create-two", 1);
    for index in [0, 2] {
        let current = keys.bootstrap_workspace_id(index);
        let historical = legacy_workspace_id(&keys, index);
        assert_eq!(current.as_str().len(), 64);
        assert_eq!(historical.as_str().len(), 68);
        assert!(matches_workspace_pin((index, &current), &keys, index));
        assert!(matches_workspace_pin((index, &historical), &keys, index));
        assert!(!matches_workspace_pin((index, &current), &other, index));
        assert!(!matches_workspace_pin(
            (index, &historical),
            &keys,
            index + 1
        ));
    }
}

#[test]
fn launch_repair_names_an_unreadable_and_a_foreign_controller_target() {
    let allocation_id = "sbx-fixture";
    assert!(matches!(
        launch_repair_controller(
            &doc! { "op_quiescence_target": Bson::Null },
            allocation_id,
            None
        ),
        Ok(None)
    ));
    for unreadable in [
        Bson::from("allocation"),
        Bson::from(doc! { "kind": "unknown" }),
    ] {
        assert!(matches!(
            launch_repair_controller(
                &doc! { "op_quiescence_target": unreadable },
                allocation_id,
                None
            ),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
    let slot = QuiescenceTarget::AgentSlot {
        runtime_id: "runtime".into(),
        boot_id: "boot".into(),
        slot: "slot".into(),
        authority_fence: 1,
    };
    assert!(matches!(
        launch_repair_controller(
            &doc! { "op_quiescence_target": bson::serialize_to_document(&slot).unwrap() },
            allocation_id,
            None
        ),
        Err(SandboxStoreError::Conflict)
    ));
}
