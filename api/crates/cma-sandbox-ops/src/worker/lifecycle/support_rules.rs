//! Qualify the complete roster and route retained lifecycle refusals.

use super::super::authority_rules::claim_matches;
use cma_operation_runner::fenced_timeout::PhaseBError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("support_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct RosterEntry<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
}

// Rule — Every retained Agent belongs to this exact Sandbox and owner.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures lifecycle_roster_lineage_rule(roster, sandbox, owner, valid)))]
pub fn lifecycle_roster_lineage(roster: &[RosterEntry<'_>], sandbox: &str, owner: &str) -> bool {
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        forall|i: int| 0 <= i < index ==> #[trigger] roster_entry_matches(roster@[i], sandbox, owner),
    ))]
    for index in 0..roster.len() {
        let entry = &roster[index];
        if !claim_matches(entry.sandbox, sandbox, entry.owner, owner) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!roster_entry_matches(roster@[index as int], sandbox, owner));
                assert(exists|i: int| 0 <= i < roster@.len()
                    && !#[trigger] roster_entry_matches(roster@[i], sandbox, owner));
            }
            return false;
        }
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedStoreFailure<Text> {
    Conflict,
    Missing,
    Unavailable(Text),
    Other(Text),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RetainedFailure<Text> {
    CustodyLost,
    Unavailable(Text),
    Refused(Text),
    RetainedRuntimeUnverified,
}

// Rule — Missing or conflicting custody supersedes. Forward the existing diagnostic of the other Store failures.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_store_failure_rule(observed, result)))]
pub fn retained_store_failure<Text>(observed: RetainedStoreFailure<Text>) -> RetainedFailure<Text> {
    match observed {
        RetainedStoreFailure::Conflict | RetainedStoreFailure::Missing => {
            RetainedFailure::CustodyLost
        }
        RetainedStoreFailure::Unavailable(message) => RetainedFailure::Unavailable(message),
        RetainedStoreFailure::Other(message) => RetainedFailure::Refused(message),
    }
}

// Rule — Preserve the original distinction between lost custody, transient provider scope, unverified runtime and refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_scope_failure_rule(observed, result)))]
pub fn retained_scope_failure<Delay, Wake>(
    observed: PhaseBError<Delay, Wake>,
) -> RetainedFailure<&'static str> {
    match observed {
        PhaseBError::CustodyLost => RetainedFailure::CustodyLost,
        PhaseBError::RetryAfter(_) | PhaseBError::RetryNativeHomeAt { .. } => {
            RetainedFailure::Unavailable("provider scope temporarily unavailable")
        }
        PhaseBError::Fatal | PhaseBError::CreateCredentialExpiry => {
            RetainedFailure::Refused("provider scope refused")
        }
        PhaseBError::RetainedRuntimeUnverified => RetainedFailure::RetainedRuntimeUnverified,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetainedProviderFailure {
    StaleFence,
    Unavailable,
    InputAuthorityUnavailable,
    NativeClaimNotReady,
    TransactionCleanupCapacityExhausted,
    Other,
}

// Rule — Preserve stale custody and issue exactly a one-second delay only for the four retryable provider dispositions.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retained_provider_failure_rule(observed, result)))]
pub fn retained_provider_failure(observed: RetainedProviderFailure) -> PhaseBError<u64, ()> {
    match observed {
        RetainedProviderFailure::StaleFence => PhaseBError::CustodyLost,
        RetainedProviderFailure::Unavailable
        | RetainedProviderFailure::InputAuthorityUnavailable
        | RetainedProviderFailure::NativeClaimNotReady
        | RetainedProviderFailure::TransactionCleanupCapacityExhausted => {
            PhaseBError::RetryAfter(1)
        }
        RetainedProviderFailure::Other => PhaseBError::Fatal,
    }
}
