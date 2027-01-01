use super::managed_key_rules::managed_revocation_key;

#[test]
fn a_prepared_identity_admits_only_managed_provider_keys() {
    let prepared = Some(("issuer", "request"));
    assert_eq!(
        managed_revocation_key(prepared, "key_1"),
        Some(("issuer", "request", "key_1"))
    );
    assert_eq!(managed_revocation_key(None, "key_1"), None);
    for key in ["", "bad/key", "clé", "provided-", "provided-fixture"] {
        assert_eq!(managed_revocation_key(prepared, key), None);
    }
    for key in ["provided", "Provided-key"] {
        assert_eq!(
            managed_revocation_key(prepared, key),
            Some(("issuer", "request", key))
        );
    }
    let maximum = "a".repeat(256);
    assert_eq!(
        managed_revocation_key(prepared, &maximum),
        Some(("issuer", "request", maximum.as_str()))
    );
    assert_eq!(managed_revocation_key(prepared, &"a".repeat(257)), None);
}
