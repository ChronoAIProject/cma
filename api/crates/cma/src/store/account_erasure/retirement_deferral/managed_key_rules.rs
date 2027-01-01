//! Limit late key revocation to keys issued under a prepared identity.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("managed_key_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(admitted =>
    ensures erasure_managed_revocation_key_rule(prepared, key, admitted),
))]
pub fn managed_revocation_key<'a>(
    prepared: Option<(&'a str, &'a str)>,
    key: &'a str,
) -> Option<(&'a str, &'a str, &'a str)> {
    let Some((issuer, request)) = prepared else {
        return None;
    };
    let provided = [b'p', b'r', b'o', b'v', b'i', b'd', b'e', b'd', b'-'];
    if cma_auth::auth::keys::valid_provider_key_id(key) && !key.as_bytes().starts_with(&provided) {
        Some((issuer, request, key))
    } else {
        None
    }
}
