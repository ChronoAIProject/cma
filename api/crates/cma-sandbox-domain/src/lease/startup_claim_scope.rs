//! Decide whether a member may look for a startup at all. Every store asks this before it reads a row.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("startup_claim_scope_spec.rs");

/// What a member holds when it looks for a startup.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct ClaimScope<'a> {
    /// Whether the placement rule admits the candidate.
    pub placed: bool,
    pub protocol: u32,
    pub member: &'a str,
    /// The member of the manager in this process, when there is one.
    pub local: Option<&'a str>,
}

// Rule — A member looks for a startup only inside its placement, with the current protocol, under a name that is neither empty nor the one of an unclaimed startup, and only as the manager of this process when there is one.
#[cfg_attr(verus_keep_ghost, verus_spec(admitted => ensures startup_scope_rule(scope, protocol, unclaimed, admitted)))]
pub fn claim_scope_admits(scope: &ClaimScope<'_>, protocol: u32, unclaimed: &str) -> bool {
    if !scope.placed || scope.protocol != protocol {
        return false;
    }
    if scope.member == "" || scope.member == unclaimed {
        return false;
    }
    match scope.local {
        None => true,
        Some(local) => local == scope.member,
    }
}
