verus! {
    pub open spec fn claim_guard_identity_rule(
        guard: ClaimGuardIdentity<'_>, operation: ClaimGuardIdentity<'_>, accepted: bool,
    ) -> bool {
        accepted == (
            (guard.operation_id@, guard.origin_fence, guard.runtime_generation, guard.claim_key@)
                == (operation.operation_id@, operation.origin_fence, operation.runtime_generation, operation.claim_key@)
        )
    }
}
