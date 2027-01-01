//! Interpret the original owner HTTP response and committed successor identity.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("provider_ownership_recovery_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const OWNERSHIP_RESPONSE_LIMIT: usize = 4096;

#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures ownership_reply_chunk_rule(retained, incoming, fits)))]
pub fn ownership_reply_chunk_fits(retained: usize, incoming: usize) -> bool {
    incoming <= OWNERSHIP_RESPONSE_LIMIT.saturating_sub(retained)
}

#[cfg_attr(verus_keep_ghost, verus_spec(success => ensures ownership_reply_success_rule(status, success)))]
pub fn ownership_reply_success(status: u16) -> bool {
    matches!(status, 200..=299)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SandboxOwnershipResponse {
    Accept,
    WatermarkUnavailable,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures sandbox_ownership_response_rule(path, watermark, status, route)))]
pub fn sandbox_ownership_response(
    path: &str,
    watermark: &str,
    status: u16,
) -> SandboxOwnershipResponse {
    if ownership_reply_success(status) {
        SandboxOwnershipResponse::Accept
    } else if path == watermark && status == 404 {
        SandboxOwnershipResponse::WatermarkUnavailable
    } else {
        SandboxOwnershipResponse::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CommittedReceiverIdentity<'a> {
    pub sandbox: &'a str,
    pub generation: u64,
    pub home: &'a str,
    pub boot: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_spec(exact => ensures committed_receiver_identity_rule(observed, committed, exact)))]
pub fn committed_receiver_identity_matches(
    observed: CommittedReceiverIdentity<'_>,
    committed: CommittedReceiverIdentity<'_>,
) -> bool {
    observed.sandbox == committed.sandbox
        && observed.generation == committed.generation
        && observed.home == committed.home
        && observed.boot == committed.boot
}
