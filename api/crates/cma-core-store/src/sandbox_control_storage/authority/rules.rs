//! Decide whether a transaction may use the authorization of a Sandbox control.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// How far the authority of a control is proved.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAuthority {
    /// The request is the authorized one. Its resource must still be read.
    Unread,
    Proved,
    Refused,
}

// Rule — Only the exact request that was authorized is proved, and only by current rows that the authorization still permits.
#[cfg_attr(verus_keep_ghost, verus_spec(proved => ensures control_proof_rule(same_request, permitted, proved)))]
pub fn control_authority(same_request: bool, permitted: Option<bool>) -> ControlAuthority {
    if !same_request {
        return ControlAuthority::Refused;
    }
    match permitted {
        None => ControlAuthority::Unread,
        Some(true) => ControlAuthority::Proved,
        Some(false) => ControlAuthority::Refused,
    }
}
