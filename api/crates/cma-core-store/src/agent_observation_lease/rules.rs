//! Stored observation lease version, token shape and refresh ordering.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures observation_lease_version_rule(version, valid)))]
pub fn supported_version(version: i64) -> bool {
    version == 1
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures observation_lease_identity_rule(epoch, expires, next, agent_bytes, instance_bytes, valid)))]
pub fn lease_identity_shape(
    epoch: u64,
    expires: i64,
    next: i64,
    agent_bytes: usize,
    instance_bytes: usize,
) -> bool {
    (epoch != 0 || (expires == 0 && next == 0))
        && agent_bytes > 0
        && agent_bytes <= 256
        && instance_bytes > 0
        && instance_bytes <= 256
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures observation_lease_refresh_rule(next, expires, valid)))]
pub fn refresh_within_expiry(next: i64, expires: i64) -> bool {
    next <= expires
}
