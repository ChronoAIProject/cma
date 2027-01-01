//! Bounds and outer identity of the format-2 recovery carrier.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("carrier_envelope_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CARRIER_FORMAT_VERSION: i64 = 2;

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_carrier_size_rule(bytes, allowed)))]
pub fn recovery_carrier_size_fits(bytes: usize) -> bool {
    bytes <= 32 * 1024
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_carrier_format_rule(version, allowed)))]
pub fn recovery_carrier_format_matches(version: Option<i64>) -> bool {
    version == Some(CARRIER_FORMAT_VERSION)
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures recovery_carrier_identity_rule(stored_key, stored_agent, request_key, request_agent, allowed)))]
pub fn recovery_carrier_identity_matches(
    stored_key: &str,
    stored_agent: &str,
    request_key: &str,
    request_agent: &str,
) -> bool {
    stored_key == request_key && stored_agent == request_agent
}
