//! Exact current and historical retirement credential authority.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("credential_material_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetirementVersion {
    pub grant: [u8; 16],
    pub scope: [u8; 32],
    pub granted_at_ms: u64,
    pub token_generation: Option<u64>,
}

// Rule — An admitted authority matches all recorded evidence, in the historical full-consent format when required.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures retirement_authority_matches_rule(admitted, observed, legacy_scope, result)
))]
pub fn retirement_authority_matches(
    admitted: RetirementVersion,
    observed: RetirementVersion,
    legacy_scope: Option<&[u8; 32]>,
) -> bool {
    let (scope, generation) = match legacy_scope {
        Some(scope) => (scope, None),
        None => (&observed.scope, observed.token_generation),
    };
    if admitted.granted_at_ms != observed.granted_at_ms
        || admitted.token_generation != generation
        || !same_owner_scope(&admitted.scope, scope)
    {
        return false;
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall|i: int| 0 <= i < index ==> #[trigger] admitted.grant@[i] == observed.grant@[i],
    ))]
    for index in 0..16 {
        if admitted.grant[index] != observed.grant[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!(forall|i: int| 0 <= i < 16 ==> #[trigger] admitted.grant@[i] == observed.grant@[i]));
            }
            return false;
        }
    }
    true
}

// Rule — Recorded owner scopes agree exactly when all 32 bytes match.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures same_owner_scope_rule(observed, expected, result)))]
pub fn same_owner_scope(observed: &[u8; 32], expected: &[u8; 32]) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant forall|i: int| 0 <= i < index ==> #[trigger] observed@[i] == expected@[i],
    ))]
    for index in 0..32 {
        if observed[index] != expected[index] {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!(forall|i: int| 0 <= i < 32 ==> #[trigger] observed@[i] == expected@[i]));
            }
            return false;
        }
    }
    true
}
