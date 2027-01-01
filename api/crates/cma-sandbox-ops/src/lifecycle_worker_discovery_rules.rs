//! Identify the observation that requests lost-holder recovery.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_worker_discovery_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoveryWake {
    Membership,
    Timer,
    Submission,
}

/// Rule — Only the observed membership wake permits a lost-holder scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures discovery_recovery_required_rule(wake, result)))]
pub fn discovery_recovery_required(wake: DiscoveryWake) -> bool {
    matches!(wake, DiscoveryWake::Membership)
}
