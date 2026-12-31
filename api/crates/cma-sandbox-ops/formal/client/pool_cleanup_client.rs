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
}
