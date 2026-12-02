use super::*;

#[test]
fn runtime_switches_v2_expansion_uses_an_independent_manifest() {
    let v1 = Step::PlatformRuntimeSwitches;
    let v2 = Step::PlatformRuntimeSwitchesV2;
    assert_eq!(Step::parse(v2.id()).unwrap(), v2);
    assert_ne!(v1.id(), v2.id());
    assert_eq!(
        v1.checksum(),
        "3dfa1a617508388da141576d6c680278235de6877fd94b53d116a72f79f6afd9"
    );
    assert_ne!(v1.checksum(), v2.checksum());
    assert_eq!(v2.max_changes(), 2);
    assert!(!is_command(&[]));
    assert!(invocation(&[
        "--migration-apply".into(),
        v2.id().into(),
        v2.checksum(),
        "fixture".into(),
    ])
    .is_ok());
}

#[test]
fn runtime_switches_v2_grants_collmod_only_to_explicit_apply() {
    for apply in [false, true] {
        let role = authority::role_for("fixture", apply, Step::PlatformRuntimeSwitchesV2);
        let grants = role.get_array("privileges").unwrap();
        let coll_mod: Vec<_> = grants
            .iter()
            .filter_map(|grant| {
                let grant = grant.as_document().unwrap();
                let actions = grant.get_array("actions").unwrap();
                actions.contains(&"collMod".into()).then(|| {
                    let collection = grant
                        .get_document("resource")
                        .unwrap()
                        .get_str("collection")
                        .unwrap();
                    assert_eq!(actions, &vec!["listIndexes".into(), "collMod".into()]);
                    collection
                })
            })
            .collect();
        assert_eq!(
            coll_mod.as_slice(),
            if apply {
                &[
                    "platform_runtime_switches",
                    "platform_runtime_switch_changes",
                ][..]
            } else {
                &[]
            }
        );
    }
    let role = authority::role_for("fixture", true, Step::PlatformRuntimeSwitches);
    assert!(!role.to_string().contains("collMod"));
}
