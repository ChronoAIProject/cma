//! Classify the refusals and conflicts of one Agent publication.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Why one publication did not become current.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicationFailure {
    KnownAbortedCas,
    OwnerAuthorityRefused,
    WorkLeaseChanged,
    UnknownCommit,
}

/// The check that returned one refusal.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub enum RefusalSource {
    OwnerAuthority,
    /// The validation of the Agent, with whether it still holds the published work lease.
    Validation {
        lease_held: bool,
    },
}

// Rule — A conflict names the refused owner, or the work lease that the Agent no longer holds.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_refusal_rule(conflict, source, result)))]
pub fn publication_refusal(conflict: bool, source: RefusalSource) -> Option<PublicationFailure> {
    if !conflict {
        return None;
    }
    match source {
        RefusalSource::OwnerAuthority => Some(PublicationFailure::OwnerAuthorityRefused),
        RefusalSource::Validation { lease_held } => {
            if lease_held {
                None
            } else {
                Some(PublicationFailure::WorkLeaseChanged)
            }
        }
    }
}

// Rule — Only the MongoDB code 112 is a write conflict.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_conflict_rule(code, result)))]
pub fn write_conflict(code: Option<i32>) -> bool {
    code == Some(112)
}

// Rule — Every attempt after the first waits before it starts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_waits_rule(attempt, result)))]
pub fn retry_waits(attempt: usize) -> bool {
    attempt > 0
}

// Rule — Report a publication that took 100 milliseconds or more, or more than one attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publication_reported_rule(elapsed_ms, attempts, result)))]
pub fn publication_reported(elapsed_ms: u64, attempts: usize) -> bool {
    elapsed_ms >= 100 || attempts > 1
}

// Rule — An elapsed time keeps its milliseconds, or the largest number that the report can hold.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures elapsed_time_rule(milliseconds, result)))]
pub fn elapsed_milliseconds(milliseconds: u128) -> u64 {
    if milliseconds <= u64::MAX as u128 {
        milliseconds as u64
    } else {
        u64::MAX
    }
}

// Rule — Every publication failure has its own fixed label.
#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures publication_failure_label_rule(failure, name)))]
pub fn failure_label(failure: PublicationFailure) -> &'static str {
    match failure {
        PublicationFailure::KnownAbortedCas => "known_aborted_cas",
        PublicationFailure::OwnerAuthorityRefused => "owner_authority_refused",
        PublicationFailure::WorkLeaseChanged => "work_lease_changed",
        PublicationFailure::UnknownCommit => "unknown_commit",
    }
}
