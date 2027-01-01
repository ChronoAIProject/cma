verus! {
pub open spec fn pool_guard_payload_rule(sandbox_origin: bool, required_valid: bool, exact_sandbox: bool, prepared: bool, system_owner: bool, optional_valid: bool, result: Result<(), GuardRefusal>) -> bool {
    let owner_ok = !prepared || system_owner;
    match result {
        Ok(()) => sandbox_origin && required_valid && exact_sandbox && owner_ok && optional_valid,
        Err(GuardRefusal::Origin) => !sandbox_origin,
        Err(GuardRefusal::Identity) => sandbox_origin && (!required_valid || (exact_sandbox && owner_ok && !optional_valid)),
        Err(GuardRefusal::Sandbox) => sandbox_origin && required_valid && !exact_sandbox,
        Err(GuardRefusal::Owner) => sandbox_origin && required_valid && exact_sandbox && !owner_ok,
    }
}
pub open spec fn pool_guard_replay_rule(stored: PoolClaimIdentity, expected: PoolClaimIdentity, result: bool) -> bool {
    result <==> (stored.claim_key@ == expected.claim_key@ && stored.pool_id@ == expected.pool_id@ && stored.claim_name@ == expected.claim_name@ && stored.sandbox_id@ == expected.sandbox_id@ && stored.prepared == expected.prepared)
}
pub open spec fn pool_guard_adopted_rule(system_owner: bool, cleanup_kind: bool, prepared: bool, exact_claim: bool, adopted_evidence: bool, result: bool) -> bool {
    result <==> (system_owner && cleanup_kind && prepared && exact_claim && adopted_evidence)
}
pub open spec fn pool_cleanup_checkpoint_rule(first: bool, write: CheckpointWrite, result: CleanupAfterCheckpoint) -> bool {
    match result {
        CleanupAfterCheckpoint::RetryProvider => first && write is Recorded,
        CleanupAfterCheckpoint::RetryLater => (!first && write is Recorded) || write is Unavailable,
        CleanupAfterCheckpoint::Invalid => write is Invalid,
        CleanupAfterCheckpoint::Superseded => write is Superseded,
    }
}
pub open spec fn pool_cleanup_fast_retry_rule(unavailable: bool, attempts: u64, result: bool) -> bool {
    result <==> (unavailable && attempts < 30)
}

pub open spec fn cleanup_provider_observation_rule<C>(
    observed: Result<ProviderClaimObservation<C>, ProviderCleanupFailure>,
    result: CleanupObservation<C>,
) -> bool {
    match result {
        CleanupObservation::Absent(evidence) => observed == Ok(ProviderClaimObservation::Absent(evidence)),
        CleanupObservation::NeedsCheckpoint(checkpoint) => observed == Ok(ProviderClaimObservation::NeedsCheckpoint(checkpoint)),
        CleanupObservation::Retry => observed == Ok(ProviderClaimObservation::Terminating)
            || observed == Err(ProviderCleanupFailure::Unavailable),
        CleanupObservation::Rejected => observed == Err(ProviderCleanupFailure::Rejected),
    }
}

pub open spec fn cleanup_checkpoint_write_rule(
    written: Result<bool, CleanupWriteFailure>, result: CheckpointWrite,
) -> bool {
    match result {
        CheckpointWrite::Recorded => written == Ok(true),
        CheckpointWrite::Unavailable => written == Err(CleanupWriteFailure::Unavailable),
        CheckpointWrite::Invalid => written == Err(CleanupWriteFailure::Invalid),
        CheckpointWrite::Superseded => written == Ok(false) || written == Err(CleanupWriteFailure::Superseded),
    }
}

pub open spec fn cleanup_settlement_rule<W, P>(
    settlement: Result<CleanupCommit<W, P>, CleanupWriteFailure>,
    result: CleanupSettlement<W, P>,
) -> bool {
    match result {
        CleanupSettlement::Publish { disposition, pool } => settlement == Ok(CleanupCommit {
            disposition, pool, deferred: false,
        }),
        CleanupSettlement::Refuse(CleanupOutcome::Retry) => {
            matches!(settlement, Ok(receipt) if receipt.deferred)
                || settlement == Err(CleanupWriteFailure::Unavailable)
        }
        CleanupSettlement::Refuse(CleanupOutcome::Invalid) => settlement == Err(CleanupWriteFailure::Invalid),
        CleanupSettlement::Refuse(CleanupOutcome::Superseded) => settlement == Err(CleanupWriteFailure::Superseded),
        _ => false,
    }
}

pub open spec fn cleanup_worker_reply_rule<W>(
    outcome: CleanupOutcome<W>, superseded: W, result: CleanupWorkerReply<W>,
) -> bool {
    match result {
        CleanupWorkerReply::Settled(disposition) => outcome == CleanupOutcome::Committed(disposition)
            || (outcome is Superseded && disposition == superseded),
        CleanupWorkerReply::Unavailable => outcome is Retry,
        CleanupWorkerReply::InvalidPayload => outcome is Invalid,
        CleanupWorkerReply::AuthorityMismatch => outcome is Rejected,
        CleanupWorkerReply::CustodyLost => outcome is CustodyLost,
    }
}
}
