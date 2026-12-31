//! Retained identity at the Agent command authority boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Original refusal returned when Agent command authority cannot be retained.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum CommandAuthorizationError {
    #[cfg_attr(
        not(verus_keep_ghost),
        error("refresh the sign-in before submitting a command")
    )]
    RenewalRequired,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("the authority that admitted this command is no longer available")
    )]
    Revoked,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("current command authority could not be verified")
    )]
    Unavailable,
}
