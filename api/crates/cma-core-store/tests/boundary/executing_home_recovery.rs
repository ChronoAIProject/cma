use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
    claim_guard_matches, ClaimGuardIdentity,
};

#[test]
fn create_claim_guard_requires_original_identity() {
    let observed = || ClaimGuardIdentity {
        operation_id: "provision:test",
        origin_fence: 4,
        runtime_generation: 7,
        claim_key: "original-claim",
    };
    assert!(claim_guard_matches(observed(), observed()));
    for foreign in [
        ClaimGuardIdentity {
            operation_id: "other-create",
            ..observed()
        },
        ClaimGuardIdentity {
            origin_fence: 6,
            ..observed()
        },
        ClaimGuardIdentity {
            runtime_generation: 8,
            ..observed()
        },
        ClaimGuardIdentity {
            claim_key: "other-claim",
            ..observed()
        },
    ] {
        assert!(!claim_guard_matches(foreign, observed()));
    }
}
