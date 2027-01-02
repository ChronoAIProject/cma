//! Decide what one resolved recovery transaction tells its caller.
use crate::agent_capacity_recovery::{commit_result::RecoveryCommit, result_rules::ResultPhase};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// New recovery work is switched off.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Closed;

/// The commit is known to have written nothing.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct Aborted;

/// What a read says about one accepted request. An absent result is never a known abort.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum Accepted<T> {
    Recorded(T),
    Unknown,
}

// Rule — New work needs the open switch. Accepted work never asks it.
#[cfg_attr(verus_keep_ghost, verus_spec(open => ensures recovery_admission_switch_rule(enabled, open)))]
pub fn admission_switch(enabled: bool) -> Result<(), Closed> {
    if enabled {
        Ok(())
    } else {
        Err(Closed)
    }
}

// Rule — A recorded result is returned unchanged and an absent one stays unknown.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures recovery_accepted_answer_rule(stored, answer)))]
pub fn accepted_answer<T>(stored: Option<T>) -> Accepted<T> {
    match stored {
        Some(stored) => Accepted::Recorded(stored),
        None => Accepted::Unknown,
    }
}

// Rule — A claim is proposed only after its commit, and only a known abort is an error.
#[cfg_attr(verus_keep_ghost, verus_spec(answer => ensures recovery_claim_answer_rule(commit, unknown, answer)))]
pub fn claim_answer<T>(commit: RecoveryCommit<T>, unknown: T) -> Result<T, Aborted> {
    match commit {
        RecoveryCommit::Recorded(claim) => Ok(claim),
        RecoveryCommit::Unknown => Ok(unknown),
        RecoveryCommit::KnownAbort => Err(Aborted),
    }
}

// Rule — Only completed work that was found again counts as a repeated completion.
#[cfg_attr(verus_keep_ghost, verus_spec(repeated => ensures recovery_repeated_completion_rule(phase, recorded, repeated)))]
pub fn repeated_completion(phase: ResultPhase, recorded: bool) -> bool {
    recorded && matches!(phase, ResultPhase::Completed)
}
