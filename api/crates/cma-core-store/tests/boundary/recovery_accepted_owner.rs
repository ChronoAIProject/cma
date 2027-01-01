use cma_core_store::agent_capacity_recovery::accepted_owner::*;

#[test]
fn retained_recovery_requires_original_person_and_creation() {
    let original = OwnerCreation {
        key: "original",
        fingerprint: "digest",
    };
    assert!(accepted_recovery_owner_matches(
        RecoveryOwner::Person("owner"),
        "owner",
        original,
        original
    ));
    assert!(!accepted_recovery_owner_matches(
        RecoveryOwner::Person("foreign"),
        "owner",
        original,
        original
    ));
    assert!(!accepted_recovery_owner_matches(
        RecoveryOwner::Organization("owner"),
        "owner",
        original,
        original
    ));
    for changed in [
        OwnerCreation {
            key: "different",
            ..original
        },
        OwnerCreation {
            fingerprint: "different",
            ..original
        },
    ] {
        assert!(!accepted_recovery_owner_matches(
            RecoveryOwner::Person("owner"),
            "owner",
            changed,
            original
        ));
    }
}
