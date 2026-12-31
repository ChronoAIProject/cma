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
}
