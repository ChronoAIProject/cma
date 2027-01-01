verus! {

pub open spec fn matched_retirement_authority(
    admitted: RetirementVersion, observed: RetirementVersion, legacy_scope: Option<&[u8; 32]>,
) -> bool {
    admitted.granted_at_ms == observed.granted_at_ms
        && (forall|i: int| 0 <= i < 16 ==> #[trigger] admitted.grant@[i] == observed.grant@[i])
        && match legacy_scope {
            Some(scope) => admitted.token_generation.is_none() && owner_scopes_equal(&admitted.scope, scope),
            None => admitted.token_generation == observed.token_generation
                && owner_scopes_equal(&admitted.scope, &observed.scope),
        }
}

pub open spec fn retirement_authority_matches_rule(
    admitted: RetirementVersion, observed: RetirementVersion, legacy_scope: Option<&[u8; 32]>,
    result: bool,
) -> bool {
    result == matched_retirement_authority(admitted, observed, legacy_scope)
}

pub open spec fn same_owner_scope_rule(observed: &[u8; 32], expected: &[u8; 32], result: bool) -> bool {
    result == owner_scopes_equal(observed, expected)
}

pub open spec fn owner_scopes_equal(observed: &[u8; 32], expected: &[u8; 32]) -> bool {
    forall|i: int| 0 <= i < 32 ==> #[trigger] observed@[i] == expected@[i]
}

}
