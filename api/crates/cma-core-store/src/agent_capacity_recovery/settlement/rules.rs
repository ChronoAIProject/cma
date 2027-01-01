//! Decide what a claim may do with accepted work.
use crate::agent_capacity_recovery::observations::rules::ReportedDisposition;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// The answer of the recorded work to one worker.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Lease<C> {
    Granted(C),
    Waiting,
}

// Rule — Only an Agent that is being cleaned up or has ended supersedes its accepted work.
#[cfg_attr(verus_keep_ghost, verus_spec(superseded => ensures recovery_claim_superseded_rule(disposition, superseded)))]
pub fn claim_is_superseded(disposition: ReportedDisposition) -> bool {
    matches!(
        disposition,
        ReportedDisposition::CleanupOnly | ReportedDisposition::TerminalPreserved
    )
}

// Rule — A worker holds exactly the lease that the recorded work grants. Without one the work waits.
#[cfg_attr(verus_keep_ghost, verus_spec(lease => ensures recovery_claim_lease_rule(claim, lease)))]
pub fn granted_lease<C>(claim: Option<C>) -> Lease<C> {
    match claim {
        Some(claim) => Lease::Granted(claim),
        None => Lease::Waiting,
    }
}
