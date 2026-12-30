use cma_runtime::ledger_descriptor::*;

#[test]
fn retained_intents_require_exact_bindings() {
    let digest = "a".repeat(64);
    let uppercase = "A".repeat(64);
    assert!(sealed_fresh_intent(1, 4, None, &digest));
    assert!(!sealed_fresh_intent(2, 4, None, &digest));
    assert!(!sealed_fresh_intent(1, 2, None, &digest));
    assert!(!sealed_fresh_intent(1, 4, Some(5), &digest));
    assert!(!sealed_fresh_intent(1, 4, None, &uppercase));
    assert!(historical_fresh_intent(2));
    assert!(!historical_fresh_intent(4));
    assert!(conversion_intent(1, Some(1), &digest));
    assert!(!conversion_intent(1, None, &digest));
    assert!(!conversion_intent(2, Some(1), &digest));
    assert!(!conversion_intent(1, Some(1), &uppercase));
    assert!(descriptor_version(2) && descriptor_version(4));
    assert!(!descriptor_version(3));
    for generation in [5, 6, 7] {
        assert!(descriptor_predecessor(4, 5, 7, generation, &digest));
    }
    assert!(!descriptor_predecessor(2, 5, 7, 5, &digest));
    assert!(!descriptor_predecessor(4, 5, 7, 4, &digest));
    assert!(!descriptor_predecessor(4, 5, 7, 8, &digest));
    assert!(!descriptor_predecessor(4, 5, 7, 5, &uppercase));
    assert!(exact_intent_encoding(
        br#"{"version":1}"#,
        br#"{"version":1}"#
    ));
    assert!(!exact_intent_encoding(
        br#"{"version":1}"#,
        br#"{"version":1} "#
    ));
}

#[test]
fn sqlite_identity_requires_exact_application_version_and_generation() {
    assert!(descriptor_application_matches(0x434d4132));
    assert!(!descriptor_application_matches(0x434d4133));
    assert!(descriptor_database_version_matches(4, 4));
    assert!(!descriptor_database_version_matches(260, 4));
    assert!(!descriptor_database_version_matches(-252, 4));
    assert!(historical_generation_matches(5, 5));
    assert!(!historical_generation_matches(6, 5));
    assert!(!historical_generation_matches(4, 5));
    assert!(descriptor_generation_at_least_birth(5, 5));
    assert!(descriptor_generation_at_least_birth(6, 5));
    assert!(!descriptor_generation_at_least_birth(4, 5));
}

#[test]
fn descriptor_bindings_require_the_original_identity() {
    use cma_runtime::filesystem_rules::PathPart;
    let identity = |home| DescriptorIdentity {
        sandbox: "sandbox",
        home,
        admission: "fresh",
        pages: 262_144,
    };
    assert!(descriptor_identity_matches(
        identity("home"),
        identity("home"),
        5,
        5
    ));
    assert!(!descriptor_identity_matches(
        identity("other"),
        identity("home"),
        5,
        5
    ));
    assert!(!descriptor_identity_matches(
        identity("home"),
        identity("home"),
        0,
        5
    ));
    assert!(!descriptor_identity_matches(
        identity("home"),
        identity("home"),
        6,
        5
    ));

    let canonical = "00000000-0000-0000-0000-000000000000";
    assert!(descriptor_store_spelling_matches(
        canonical,
        Some(canonical)
    ));
    assert!(!descriptor_store_spelling_matches(canonical, None));
    assert!(!descriptor_store_spelling_matches(
        "00000000000000000000000000000000",
        Some(canonical)
    ));

    let path = [PathPart::Root, PathPart::Normal(b"state")];
    assert!(descriptor_path_matches(&path, &path));
    assert!(!descriptor_path_matches(&path, &path[..1]));
    assert!(!descriptor_path_matches(
        &path,
        &[PathPart::Root, PathPart::Normal(b"home")]
    ));
}
