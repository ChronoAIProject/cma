//! Exact qualification of guarded warm-pool cleanup.

use crate::pool_cleanup::{CleanupObservation, CleanupOutcome};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("pool_cleanup_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardRefusal {
    Origin,
    Identity,
    Sandbox,
    Owner,
}

// Rule — Validate sandbox origin, required identities, exact sandbox, prepared system owner, then optional identities, in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_guard_payload_rule(sandbox_origin, required_valid, exact_sandbox, prepared, system_owner, optional_valid, result)))]
pub fn pool_guard_payload(
    sandbox_origin: bool,
    required_valid: bool,
    exact_sandbox: bool,
    prepared: bool,
    system_owner: bool,
    optional_valid: bool,
) -> Result<(), GuardRefusal> {
    if !sandbox_origin {
        Err(GuardRefusal::Origin)
    } else if !required_valid {
        Err(GuardRefusal::Identity)
    } else if !exact_sandbox {
        Err(GuardRefusal::Sandbox)
    } else if prepared && !system_owner {
        Err(GuardRefusal::Owner)
    } else if !optional_valid {
        Err(GuardRefusal::Identity)
    } else {
        Ok(())
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct PoolClaimIdentity<'a> {
    pub claim_key: &'a str,
    pub pool_id: &'a str,
    pub claim_name: &'a str,
    pub sandbox_id: &'a str,
    pub prepared: bool,
}

// Rule — A repeated guard must identify the exact original five immutable payload fields.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_guard_replay_rule(stored, expected, result)))]
pub fn pool_guard_replay(stored: PoolClaimIdentity<'_>, expected: PoolClaimIdentity<'_>) -> bool {
    stored.claim_key == expected.claim_key
        && stored.pool_id == expected.pool_id
        && stored.claim_name == expected.claim_name
        && stored.sandbox_id == expected.sandbox_id
        && stored.prepared == expected.prepared
}

// Rule — System prepared adoption requires the original pool-claim kind and key and the exact adopted settlement evidence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_guard_adopted_rule(system_owner, cleanup_kind, prepared, exact_claim, adopted_evidence, result)))]
pub fn pool_guard_adopted(
    system_owner: bool,
    cleanup_kind: bool,
    prepared: bool,
    exact_claim: bool,
    adopted_evidence: bool,
) -> bool {
    system_owner && cleanup_kind && prepared && exact_claim && adopted_evidence
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointWrite {
    Recorded,
    Unavailable,
    Invalid,
    Superseded,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CleanupAfterCheckpoint {
    RetryProvider,
    RetryLater,
    Invalid,
    Superseded,
}

// Rule — Repeat the provider deletion only after the first checkpoint has durably recorded; a second checkpoint always returns to the poll loop.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_cleanup_checkpoint_rule(first, write, result)))]
pub fn pool_cleanup_checkpoint(first: bool, write: CheckpointWrite) -> CleanupAfterCheckpoint {
    match write {
        CheckpointWrite::Recorded if first => CleanupAfterCheckpoint::RetryProvider,
        CheckpointWrite::Recorded | CheckpointWrite::Unavailable => {
            CleanupAfterCheckpoint::RetryLater
        }
        CheckpointWrite::Invalid => CleanupAfterCheckpoint::Invalid,
        CheckpointWrite::Superseded => CleanupAfterCheckpoint::Superseded,
    }
}

// Rule — Only an unavailable physical cleanup in the first thirty attempts uses the one-second cleanup poll.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pool_cleanup_fast_retry_rule(unavailable, attempts, result)))]
pub fn pool_cleanup_fast_retry(unavailable: bool, attempts: u64) -> bool {
    unavailable && attempts < 30
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProviderClaimObservation<C> {
    Absent(String),
    NeedsCheckpoint(C),
    Terminating,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProviderCleanupFailure {
    Rejected,
    Unavailable,
}

// Rule — Only confirmed provider absence supplies settlement evidence. Checkpoints remain exact and termination or unavailability retries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_provider_observation_rule(observed, result)))]
pub fn cleanup_provider_observation<C>(
    observed: Result<ProviderClaimObservation<C>, ProviderCleanupFailure>,
) -> CleanupObservation<C> {
    match observed {
        Ok(ProviderClaimObservation::Absent(evidence)) => CleanupObservation::Absent(evidence),
        Ok(ProviderClaimObservation::NeedsCheckpoint(checkpoint)) => {
            CleanupObservation::NeedsCheckpoint(checkpoint)
        }
        Ok(ProviderClaimObservation::Terminating) | Err(ProviderCleanupFailure::Unavailable) => {
            CleanupObservation::Retry
        }
        Err(ProviderCleanupFailure::Rejected) => CleanupObservation::Rejected,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum CleanupWriteFailure {
    Unavailable,
    Invalid,
    Superseded,
}

// Rule — Only the original successful checkpoint write permits another provider observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_checkpoint_write_rule(written, result)))]
pub fn cleanup_checkpoint_write(written: Result<bool, CleanupWriteFailure>) -> CheckpointWrite {
    match written {
        Ok(true) => CheckpointWrite::Recorded,
        Err(CleanupWriteFailure::Unavailable) => CheckpointWrite::Unavailable,
        Err(CleanupWriteFailure::Invalid) => CheckpointWrite::Invalid,
        Ok(false) | Err(CleanupWriteFailure::Superseded) => CheckpointWrite::Superseded,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct CleanupCommit<W, P> {
    pub disposition: W,
    pub pool: Option<P>,
    pub deferred: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupSettlement<W, P> {
    Publish { disposition: W, pool: Option<P> },
    Refuse(CleanupOutcome<W>),
}

// Rule — Publish only a completed settlement, carrying its exact disposition and optional committed decrement. Deferred finality retries without publishing.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_settlement_rule(settlement, result)))]
pub fn cleanup_settlement<W, P>(
    settlement: Result<CleanupCommit<W, P>, CleanupWriteFailure>,
) -> CleanupSettlement<W, P> {
    match settlement {
        Ok(receipt) if receipt.deferred => CleanupSettlement::Refuse(CleanupOutcome::Retry),
        Ok(receipt) => CleanupSettlement::Publish {
            disposition: receipt.disposition,
            pool: receipt.pool,
        },
        Err(CleanupWriteFailure::Unavailable) => CleanupSettlement::Refuse(CleanupOutcome::Retry),
        Err(CleanupWriteFailure::Invalid) => CleanupSettlement::Refuse(CleanupOutcome::Invalid),
        Err(CleanupWriteFailure::Superseded) => {
            CleanupSettlement::Refuse(CleanupOutcome::Superseded)
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CleanupWorkerReply<W> {
    Settled(W),
    Unavailable,
    InvalidPayload,
    AuthorityMismatch,
    CustodyLost,
}

// Rule — Return the exact committed or superseded disposition, and preserve the specific retry, invalid payload, authority and custody outcomes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures cleanup_worker_reply_rule(outcome, superseded, result)))]
pub fn cleanup_worker_reply<W>(outcome: CleanupOutcome<W>, superseded: W) -> CleanupWorkerReply<W> {
    match outcome {
        CleanupOutcome::Committed(disposition) => CleanupWorkerReply::Settled(disposition),
        CleanupOutcome::Superseded => CleanupWorkerReply::Settled(superseded),
        CleanupOutcome::Retry => CleanupWorkerReply::Unavailable,
        CleanupOutcome::Invalid => CleanupWorkerReply::InvalidPayload,
        CleanupOutcome::Rejected => CleanupWorkerReply::AuthorityMismatch,
        CleanupOutcome::CustodyLost => CleanupWorkerReply::CustodyLost,
    }
}
