#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_status_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures native_status_reuse_rule(owned, direct, shared, allowed)))]
pub fn native_status_reuse_allowed(owned: bool, direct: bool, shared: bool) -> bool {
    !owned && !direct && shared
}

#[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures native_status_identity_rule(bound_id, bound_digest, sandbox_id, request_digest, matches)))]
pub fn native_status_identity_bound(
    bound_id: Option<&str>,
    bound_digest: Option<&str>,
    sandbox_id: &str,
    request_digest: &str,
) -> bool {
    bound_id == Some(sandbox_id) && bound_digest == Some(request_digest)
}
