//! Exact qualification of guarded warm-pool cleanup.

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
