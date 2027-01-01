use cma_sandbox_ops::pool_cleanup::{CleanupObservation, CleanupOutcome};
use cma_sandbox_ops::pool_cleanup_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_pool_guard_payload_rule(origin: bool, required: bool, exact: bool, prepared: bool, system: bool, optional: bool) {
    let result = pool_guard_payload(origin, required, exact, prepared, system, optional);
    assert(result.is_ok() ==> origin && required && exact && (!prepared || system));
    let accepted = pool_guard_payload(true, true, true, true, true, true);
    assert(accepted.is_ok());
    let origin = pool_guard_payload(false, false, false, true, false, false);
    assert(origin == Err(GuardRefusal::Origin));
    let owner = pool_guard_payload(true, true, true, true, false, false);
    assert(owner == Err(GuardRefusal::Owner)); // checks pool_guard_payload_rule with pool_cleanup_client::check_pool_guard_payload_rule in pool_cleanup::pool_guard_payload_rule
}
pub fn check_pool_guard_replay_rule() {
    let original = PoolClaimIdentity { claim_key: "claim", pool_id: "pool", claim_name: "name", sandbox_id: "sandbox", prepared: false };
    let identical = pool_guard_replay(original, original);
    assert(identical);
    let foreign_pool = PoolClaimIdentity { claim_key: "claim", pool_id: "other", claim_name: "name", sandbox_id: "sandbox", prepared: false };
    let same = pool_guard_replay(original, foreign_pool);
    assert(!same); // checks pool_guard_replay_rule with pool_cleanup_client::check_pool_guard_replay_rule in pool_cleanup::pool_guard_replay_rule
}
pub fn check_pool_guard_adopted_rule() {
    let accepted = pool_guard_adopted(true, true, true, true, true);
    assert(accepted);
    let missing_evidence = pool_guard_adopted(true, true, true, true, false);
    assert(!missing_evidence); // checks pool_guard_adopted_rule with pool_cleanup_client::check_pool_guard_adopted_rule in pool_cleanup::pool_guard_adopted_rule
}
pub fn check_pool_cleanup_checkpoint_rule(first: bool, write: CheckpointWrite) {
    let outcome = pool_cleanup_checkpoint(first, write);
    assert(outcome is RetryProvider ==> write is Recorded);
    let durable = pool_cleanup_checkpoint(true, CheckpointWrite::Recorded);
    assert(durable is RetryProvider);
    let unknown = pool_cleanup_checkpoint(true, CheckpointWrite::Unavailable);
    assert(unknown is RetryLater);
    let repeat = pool_cleanup_checkpoint(false, CheckpointWrite::Recorded);
    assert(repeat is RetryLater); // checks pool_cleanup_checkpoint_rule with pool_cleanup_client::check_pool_cleanup_checkpoint_rule in pool_cleanup::pool_cleanup_checkpoint_rule
}
pub fn check_pool_cleanup_fast_retry_rule(unavailable: bool, attempts: u64) {
    let eligible = pool_cleanup_fast_retry(unavailable, attempts);
    assert(eligible ==> unavailable);
    let initial = pool_cleanup_fast_retry(true, 29);
    assert(initial);
    let exhausted = pool_cleanup_fast_retry(true, 30);
    assert(!exhausted); // checks pool_cleanup_fast_retry_rule with pool_cleanup_client::check_pool_cleanup_fast_retry_rule in pool_cleanup::pool_cleanup_fast_retry_rule
}

pub fn check_cleanup_provider_observation_rule(evidence: String, checkpoint: u8) {
    let rejected = cleanup_provider_observation::<u8>(Err(ProviderCleanupFailure::Rejected));
    assert(rejected is Rejected); // checks cleanup_provider_observation_rule with pool_cleanup_client::check_cleanup_provider_observation_rule in pool_cleanup::cleanup_port_observations_preserve_refusals_and_evidence
    let ghost original = evidence@;
    let absent = cleanup_provider_observation::<u8>(Ok(ProviderClaimObservation::Absent(evidence)));
    assert(match absent { CleanupObservation::Absent(observed) => observed@ == original, _ => false });
    let pending = cleanup_provider_observation(Ok(ProviderClaimObservation::NeedsCheckpoint(checkpoint)));
    assert(match pending { CleanupObservation::NeedsCheckpoint(observed) => observed == checkpoint, _ => false });
    let terminating = cleanup_provider_observation::<u8>(Ok(ProviderClaimObservation::Terminating));
    assert(terminating is Retry);
}

pub fn check_cleanup_checkpoint_write_rule() {
    let stored = cleanup_checkpoint_write(Ok(true));
    assert(stored is Recorded); // checks cleanup_checkpoint_write_rule with pool_cleanup_client::check_cleanup_checkpoint_write_rule in pool_cleanup::cleanup_port_observations_preserve_refusals_and_evidence
    let superseded = cleanup_checkpoint_write(Ok(false));
    assert(superseded is Superseded);
    let unknown = cleanup_checkpoint_write(Err(CleanupWriteFailure::Unavailable));
    assert(unknown is Unavailable);
    let invalid = cleanup_checkpoint_write(Err(CleanupWriteFailure::Invalid));
    assert(invalid is Invalid);
}

pub fn check_cleanup_settlement_rule(actual: u8, pool: u16) {
    let deferred = cleanup_settlement(Ok(CleanupCommit { disposition: actual, pool: Some(pool), deferred: true }));
    assert(match deferred { CleanupSettlement::Refuse(CleanupOutcome::Retry) => true, _ => false }); // checks cleanup_settlement_rule with pool_cleanup_client::check_cleanup_settlement_rule in pool_cleanup::settlement_reports_only_the_committed_decrement
    let completed = cleanup_settlement(Ok(CleanupCommit { disposition: actual, pool: Some(pool), deferred: false }));
    assert(match completed {
        CleanupSettlement::Publish { disposition, pool: target } => disposition == actual && target == Some(pool),
        _ => false,
    });
    let no_decrement = cleanup_settlement(Ok(CleanupCommit::<u8, u16> { disposition: actual, pool: None, deferred: false }));
    assert(match no_decrement {
        CleanupSettlement::Publish { disposition, pool } => disposition == actual && pool is None,
        _ => false,
    });
}

pub fn check_cleanup_worker_reply_rule(disposition: u8, superseded: u8) {
    let denied = cleanup_worker_reply(CleanupOutcome::Rejected, superseded);
    assert(denied is AuthorityMismatch); // checks cleanup_worker_reply_rule with pool_cleanup_client::check_cleanup_worker_reply_rule in pool_cleanup::cleanup_port_observations_preserve_refusals_and_evidence
    let committed = cleanup_worker_reply(CleanupOutcome::Committed(disposition), superseded);
    assert(match committed { CleanupWorkerReply::Settled(result) => result == disposition, _ => false });
    let superseded_result = cleanup_worker_reply(CleanupOutcome::Superseded, superseded);
    assert(match superseded_result { CleanupWorkerReply::Settled(result) => result == superseded, _ => false });
    let lost = cleanup_worker_reply(CleanupOutcome::CustodyLost, superseded);
    assert(lost is CustodyLost);
}

}
