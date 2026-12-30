use cma_core_store::sandbox_storage::executing_home_recovery::rules::{
    claim_guard_matches, ClaimGuardIdentity,
};
use vstd::prelude::*;

verus! {
    pub fn linked_create_claim_guard(guard: ClaimGuardIdentity<'_>, operation: ClaimGuardIdentity<'_>) {
        let guard_id = guard.operation_id;
        let guard_origin = guard.origin_fence;
        let operation_id = operation.operation_id;
        let operation_origin = operation.origin_fence;
        let accepted = claim_guard_matches(guard, operation);
        let exact = claim_guard_matches(
            ClaimGuardIdentity { operation_id: "provision", origin_fence: 4, runtime_generation: 7, claim_key: "claim" },
            ClaimGuardIdentity { operation_id: "provision", origin_fence: 4, runtime_generation: 7, claim_key: "claim" },
        );
        let foreign = claim_guard_matches(
            ClaimGuardIdentity { operation_id: "provision", origin_fence: 3, runtime_generation: 7, claim_key: "claim" },
            ClaimGuardIdentity { operation_id: "provision", origin_fence: 4, runtime_generation: 7, claim_key: "claim" },
        );
        assert((accepted ==> guard_id@ == operation_id@ && guard_origin == operation_origin) && exact && !foreign); // checks claim_guard_identity_rule with executing_home_recovery_client::linked_create_claim_guard in executing_home_recovery::create_claim_guard_requires_original_identity
    }
}
