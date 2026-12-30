#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("config_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum EndpointMode {
    Tcp,
    VerifiedTls,
    Unsupported,
}

/// Bound the input passed to the connection URL parser.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures endpoint_length_rule(bytes, result)))]
pub fn endpoint_length_allowed(bytes: usize) -> bool {
    bytes != 0 && bytes <= 2048
}

/// Refuse transports outside TCP and TLS with peer verification.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures endpoint_mode_rule(mode, result)))]
pub fn endpoint_mode_allowed(mode: EndpointMode) -> bool {
    matches!(mode, EndpointMode::Tcp | EndpointMode::VerifiedTls)
}
