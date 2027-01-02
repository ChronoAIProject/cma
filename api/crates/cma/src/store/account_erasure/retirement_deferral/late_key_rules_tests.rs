use super::late_key_rules::{
    late_issuance_matches, look_for_late_issuance, managed_material_key, LateMaterial,
};

fn stored_key(source: Option<Result<bool, ()>>, key: Option<&str>) -> Option<&str> {
    managed_material_key(
        LateMaterial {
            sandbox: Some("sandbox"),
            owner: Some("owner"),
            generation: Some(2),
            source,
            key,
        },
        "sandbox",
        "owner",
        2,
    )
}

#[test]
fn only_empty_managed_custody_reads_late_issuance() {
    assert!(look_for_late_issuance(true, false, false, false));
    assert!(!look_for_late_issuance(false, false, false, false));
    assert!(!look_for_late_issuance(true, true, false, false));
    assert!(!look_for_late_issuance(true, false, true, false));
    assert!(!look_for_late_issuance(true, false, false, true));
}

#[test]
fn only_the_matching_accepted_issuance_can_supply_material() {
    assert!(late_issuance_matches(true, "owner", "owner"));
    assert!(!late_issuance_matches(false, "owner", "owner"));
    assert!(!late_issuance_matches(true, "owner", "other"));
}

#[test]
fn managed_material_returns_only_the_stored_key() {
    assert_eq!(stored_key(Some(Ok(true)), Some("key")), Some("key"));
    assert_eq!(stored_key(Some(Ok(true)), None), None);
    assert_eq!(stored_key(Some(Ok(false)), Some("key")), None);
    assert_eq!(stored_key(Some(Ok(false)), None), None);
}

#[test]
fn late_material_distinguishes_missing_source_from_unreadable_source() {
    assert_eq!(stored_key(None, Some("legacy")), Some("legacy"));
    assert_eq!(stored_key(Some(Ok(true)), Some("managed")), Some("managed"));
    assert_eq!(stored_key(Some(Ok(false)), Some("provided")), None);
    assert_eq!(stored_key(Some(Err(())), Some("damaged")), None);
    assert_eq!(stored_key(None, None), None);
}

#[test]
fn foreign_revocation_refuses_the_exact_late_key() {
    use super::late_key_rules::{cleared_late_key, RevocationCustody};

    let classify = |sandbox, owner, key| {
        cleared_late_key(
            "candidate",
            RevocationCustody {
                sandbox,
                owner,
                key,
            },
            "sandbox",
            "owner",
            "key",
        )
    };
    assert_eq!(
        classify(Some("sandbox"), Some("owner"), Some("key")),
        Some("candidate")
    );
    assert_eq!(classify(Some("sandbox"), Some("other"), Some("key")), None);
    assert_eq!(classify(Some("sandbox"), None, Some("key")), None);
    assert_eq!(classify(Some("other"), Some("owner"), Some("key")), None);
    assert_eq!(classify(Some("sandbox"), Some("owner"), None), None);
}

#[test]
fn only_exact_material_custody_can_supply_the_key() {
    for (sandbox, owner, generation) in [
        (None, Some("owner"), Some(2)),
        (Some("sandbox"), None, Some(2)),
        (Some("sandbox"), Some("other"), Some(2)),
        (Some("sandbox"), Some("owner"), None),
        (Some("sandbox"), Some("owner"), Some(3)),
    ] {
        let material = LateMaterial {
            sandbox,
            owner,
            generation,
            source: None,
            key: Some("key"),
        };
        assert_eq!(managed_material_key(material, "sandbox", "owner", 2), None);
    }
}

#[test]
fn late_key_route_preserves_the_pin_or_binds_the_exact_service() {
    use super::late_key_rules::{late_key_connection, LateKeyConnection};
    use LateKeyConnection::{Refuse, Use};

    assert!(matches!(late_key_connection(None, None), Use(None)));
    assert!(matches!(
        late_key_connection(Some("pin"), None),
        Use(Some("pin"))
    ));
    assert!(matches!(
        late_key_connection(None, Some(Ok("route"))),
        Use(Some("route"))
    ));
    assert!(matches!(
        late_key_connection(Some("pin"), Some(Ok("pin"))),
        Use(Some("pin"))
    ));
    assert!(matches!(
        late_key_connection(Some("pin"), Some(Ok("foreign"))),
        Refuse
    ));
    assert!(matches!(late_key_connection(None, Some(Err(()))), Refuse));
    assert!(matches!(
        late_key_connection(Some("pin"), Some(Err(()))),
        Refuse
    ));
}
