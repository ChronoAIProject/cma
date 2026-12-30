use cma_platform::rules::{
    retained_profile_field_matches, retained_profile_kind, retained_profile_record_allowed,
    RetainedProfileKind,
};

#[test]
fn retained_profile_kind_requires_both_fences_and_a_timestamp() {
    assert!(matches!(
        retained_profile_kind(Some(true), Some(true), true, Some("workspace")),
        Some(RetainedProfileKind::Workspace)
    ));
    assert!(retained_profile_kind(Some(true), Some(true), false, Some("agent")).is_none());
    assert!(retained_profile_kind(Some(true), None, true, Some("agent")).is_none());
    assert!(retained_profile_kind(Some(true), Some(true), true, Some("unknown")).is_none());
}

#[test]
fn retained_profile_rules_bind_mirrors_and_legacy_identities() {
    assert!(retained_profile_field_matches(
        Some("deleted-account"),
        Some("deleted-account"),
        "deleted-account"
    ));
    assert!(!retained_profile_field_matches(
        Some("deleted-account"),
        Some("original-owner"),
        "deleted-account"
    ));
    assert!(retained_profile_record_allowed(
        false,
        false,
        "retired",
        Some("retired"),
        None,
        Some("")
    ));
    assert!(!retained_profile_record_allowed(
        false,
        true,
        "retired",
        Some("retired"),
        Some("profile-a"),
        Some("profile-a")
    ));
}
