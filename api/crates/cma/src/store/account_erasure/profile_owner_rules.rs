//! Personal Profile discovery requires the row's own scalar owner.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("profile_owner_rules_spec.rs");

/// The actual scalar owner and scalar identity must agree with the owned scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures profile_owned_identity_rule(expected, owner, id, result),
))]
pub fn profile_owned_identity<'a>(
    expected: &str,
    owner: Option<&str>,
    id: Option<&'a str>,
) -> Option<&'a str> {
    match (owner, id) {
        (Some(owner), Some(id)) if owner == expected => Some(id),
        _ => None,
    }
}
