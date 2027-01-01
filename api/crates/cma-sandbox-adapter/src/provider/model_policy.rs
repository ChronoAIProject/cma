//! Classify runtime status and provider HTTP errors at the existing boundaries.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("model_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProviderHttpRejection {
    AtCapacity,
    Unavailable,
    Rejected,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_status_is_running_rule(status, result)))]
pub fn provider_status_is_running(status: Option<&[u8]>) -> bool {
    let Some(state) = status else {
        return false;
    };
    state.len() == 7
        && matches!(state[0], b'r' | b'R')
        && matches!(state[1], b'u' | b'U')
        && matches!(state[2], b'n' | b'N')
        && matches!(state[3], b'n' | b'N')
        && matches!(state[4], b'i' | b'I')
        && matches!(state[5], b'n' | b'N')
        && matches!(state[6], b'g' | b'G')
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures provider_http_rejection_rule(status, result)))]
pub fn provider_http_rejection(status: u16) -> ProviderHttpRejection {
    match status {
        429 => ProviderHttpRejection::AtCapacity,
        404 => ProviderHttpRejection::Unavailable,
        _ => ProviderHttpRejection::Rejected,
    }
}
