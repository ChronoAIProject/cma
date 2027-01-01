use cma_sandbox_ops::credential_material_rules::{
    retirement_authority_matches, same_owner_scope, RetirementVersion,
};
use vstd::prelude::*;

verus! {

pub fn check_retirement_authority_matches_rule() {
    let current = RetirementVersion {
        grant: [1u8; 16], scope: [2u8; 32], granted_at_ms: 11, token_generation: Some(7),
    };
    let matched = retirement_authority_matches(current, current, None);
    assert(matched);
    let later = RetirementVersion { granted_at_ms: 12, ..current };
    let matched = retirement_authority_matches(later, current, None);
    assert(!matched); // checks retirement_authority_matches_rule with check_retirement_authority_matches_rule in credential_material::retirement_authority_matches_rule
    let legacy = RetirementVersion { scope: [3u8; 32], token_generation: None, ..current };
    let matched = retirement_authority_matches(legacy, current, Some(&legacy.scope));
    assert(matched);
}

pub fn check_same_owner_scope_rule(observed: &[u8; 32], expected: &[u8; 32]) {
    let result = same_owner_scope(observed, expected);
    assert(result ==> observed@[0] == expected@[0]);
    let scope = [1u8; 32];
    let matched = same_owner_scope(&scope, &scope);
    assert(matched);
    let mut other = scope;
    other[31] = 2;
    let matched = same_owner_scope(&scope, &other);
    assert(!matched); // checks same_owner_scope_rule with check_same_owner_scope_rule in credential_material::same_owner_scope_rule
}

}
