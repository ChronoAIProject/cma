use super::{remove_share, revocation, DocumentError, DocumentShare};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("grants_spec.rs");

/// Rule — Remove every matching grant and keep all other entries in their original order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures revoke_grants_result(old(shares)@, final(shares)@, subject, result)))]
pub fn revoke_grants(shares: &mut Vec<DocumentShare>, subject: &str) -> Result<(), DocumentError> {
    let len = shares.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant shares.len() <= len, len == old(shares)@.len(),
        retained_grants(old(shares)@, shares@, subject), decreases shares.len()))]
    while remove_share(shares, subject) {}
    revocation(shares.len() != len)
}
