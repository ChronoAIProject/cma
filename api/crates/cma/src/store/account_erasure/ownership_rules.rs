//! Ownership observations that protect rows from account erasure.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ownership_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RowProtection {
    Protect,
    ReadLineage,
    Unprotected,
}

/// An organization target protects the row before any lineage is read.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures erasure_row_protection_rule(organization_target, lineage, plan),
))]
pub fn row_protection(organization_target: bool, lineage: Option<&[bool]>) -> RowProtection {
    if organization_target {
        return RowProtection::Protect;
    }
    let Some(observations) = lineage else {
        return RowProtection::ReadLineage;
    };
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= observations.len(), !organization_target, lineage == Some(observations),
            forall |i: int| 0 <= i < index ==> !#[trigger] observations@[i],
        decreases observations.len() - index,
    ))]
    while index < observations.len() {
        if observations[index] {
            #[cfg(verus_keep_ghost)]
            proof! {
                assert(protected_lineage(observations@)) by {
                    assert(observations@[index as int]);
                }
            }
            return RowProtection::Protect;
        }
        index += 1;
    }
    RowProtection::Unprotected
}

/// Explicit foreign ownership always protects. Some live kinds also require an owner.
#[cfg_attr(verus_keep_ghost, verus_spec(protected =>
    ensures erasure_owner_protection_rule(subject, owners@, require_owner, protected),
))]
pub fn owner_protection(subject: &str, owners: &[&str], require_owner: bool) -> bool {
    if require_owner && owners.is_empty() {
        return true;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= owners.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] owners@[i]@ == subject@,
        decreases owners.len() - index
    ))]
    while index < owners.len() {
        if owners[index] != subject {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(owners@[index as int]@ != subject@);
            }
            return true;
        }
        index += 1;
    }
    false
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RootProtection {
    Organization,
    Foreign,
    Unprotected,
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures erasure_root_protection_rule(subject, owner_kind, owner, plan),
))]
pub fn root_protection(
    subject: &str,
    owner_kind: Option<&str>,
    owner: Option<&str>,
) -> RootProtection {
    if owner_kind == Some("organization") {
        return RootProtection::Organization;
    }
    match owner {
        Some(owner) if owner != subject => RootProtection::Foreign,
        _ => RootProtection::Unprotected,
    }
}
