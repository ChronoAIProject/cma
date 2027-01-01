use cma_sandbox_ops::credential_material_rules::{
    retirement_authority_matches, same_owner_scope, RetirementVersion,
};

#[test]
fn retirement_authority_matches_rule() {
    let current = RetirementVersion {
        grant: [1; 16],
        scope: [2; 32],
        granted_at_ms: 11,
        token_generation: Some(7),
    };
    let mut altered_grant = current;
    altered_grant.grant[15] = 4;
    assert!(retirement_authority_matches(current, current, None));
    assert!(!retirement_authority_matches(current, altered_grant, None));
    assert!(!retirement_authority_matches(
        current,
        RetirementVersion {
            granted_at_ms: 12,
            ..current
        },
        None,
    ));
    let historical = RetirementVersion {
        scope: [3; 32],
        token_generation: None,
        ..current
    };
    assert!(!retirement_authority_matches(historical, current, None));
    assert!(retirement_authority_matches(
        historical,
        current,
        Some(&historical.scope)
    ));
    assert!(!retirement_authority_matches(
        historical,
        current,
        Some(&current.scope)
    ));
}

#[test]
fn same_owner_scope_rule() {
    let scope = [1; 32];
    let mut other = scope;
    other[31] = 2;
    assert!(same_owner_scope(&scope, &scope));
    assert!(!same_owner_scope(&scope, &other));
}
