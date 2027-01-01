use cma_core_store::agent_worker_transaction::startup_custody::rules::*;
use cma_sandbox_domain::{lease::MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

fn equal(a: &u8, b: &u8) -> (same: bool)
    ensures same == (*a == *b),
{
    *a == *b
}

fn no() -> (served: bool)
    ensures !served,
{
    false
}

fn a_running_start_is_held_until_its_deadline() {
    let start = MajorOpKind::StartAgent;
    let running = custody_clock(start, OpExecPhase::Executing, false);
    let ending = custody_clock(start, OpExecPhase::FencingRollback, false);
    let recovered = custody_clock(start, OpExecPhase::FencingRollback, true);
    let stop = custody_clock(MajorOpKind::StopAgent, OpExecPhase::Executing, true);
    assert(running == Some(CustodyClock::UntilDeadline) && ending is None && recovered == Some(CustodyClock::LeaseOnly) && stop is None); // checks custody_clock_rule with startup_custody_client::a_running_start_is_held_until_its_deadline in startup_custody::a_running_start_is_held_until_its_deadline
}

fn a_receiver_is_the_claimed_one_only_in_the_same_form() {
    let same = same_receiver(StoredEpoch::Number(4), StoredEpoch::Number(4));
    let none = same_receiver(StoredEpoch::Null, StoredEpoch::Null);
    let moved = same_receiver(StoredEpoch::Number(5), StoredEpoch::Number(4));
    let absent = same_receiver(StoredEpoch::Absent, StoredEpoch::Null);
    let other = same_receiver(StoredEpoch::Other, StoredEpoch::Other);
    assert(same && none && !moved && !absent && !other); // checks startup_epoch_rule with startup_custody_client::a_receiver_is_the_claimed_one_only_in_the_same_form in startup_custody::a_receiver_is_the_claimed_one_only_in_the_same_form
}

fn a_changed_worktree_ends_the_claim() {
    let kept = claimed_parents(true, &1u8, &1u8, equal);
    let moved = claimed_parents(true, &2u8, &1u8, equal);
    let other = claimed_parents(false, &1u8, &1u8, equal);
    assert(kept && !moved && !other); // checks claimed_parents_rule with startup_custody_client::a_changed_worktree_ends_the_claim in startup_custody::a_changed_parent_ends_the_claim
}

fn only_the_incumbent_renews_a_startup() {
    let read = custody_step(&1u8, None, equal);
    let renewed = custody_step(&1u8, Some(&1u8), equal);
    let refused = custody_step(&1u8, Some(&2u8), equal);
    assert(read is Keep && renewed is Renew && refused is Refuse); // checks custody_step_rule with startup_custody_client::only_the_incumbent_renews_a_startup in startup_custody::only_the_incumbent_renews_a_startup
}

fn an_unknown_lease_is_kept_only_with_its_receiver() {
    let unowned = lease_confirmed(true, false, no);
    let missing = lease_confirmed(false, false, no);
    let unserved = lease_confirmed(true, true, no);
    assert(unowned && !missing && !unserved); // checks lease_confirmation_rule with startup_custody_client::an_unknown_lease_is_kept_only_with_its_receiver in startup_custody::an_unknown_lease_is_kept_only_with_its_receiver
}

fn a_startup_keeps_its_operation_and_its_receiver() {
    let both = startup_claimed(true, StoredEpoch::Number(4), StoredEpoch::Number(4));
    let operation = startup_claimed(false, StoredEpoch::Number(4), StoredEpoch::Number(4));
    let receiver = startup_claimed(true, StoredEpoch::Number(5), StoredEpoch::Number(4));
    assert(both && !operation && !receiver); // checks startup_claimed_rule with startup_custody_client::a_startup_keeps_its_operation_and_its_receiver in startup_custody::a_startup_keeps_its_operation_and_its_receiver
}

fn only_a_renewed_lease_is_committed() {
    let renewed = renewal_committed(true, true);
    let read = renewal_committed(true, false);
    let refused = renewal_committed(false, true);
    assert(renewed && !read && !refused); // checks custody_commit_rule with startup_custody_client::only_a_renewed_lease_is_committed in startup_custody::only_a_renewed_lease_is_committed
}

proof fn a_claimed_worktree_has_one_answer<W, F: FnOnce(&W, &W) -> bool>(
    same_parents: bool, held: &W, claimed: &W, same: F, one: bool, other: bool,
)
    requires
        same_parents ==> cma_core_store::rules::answers_once_for(same, held, claimed),
        claimed_parents_rule(same_parents, held, claimed, same, one),
        claimed_parents_rule(same_parents, held, claimed, same, other),
    ensures one == other,
{
}

proof fn a_custody_step_has_one_answer<L, F: FnOnce(&L, &L) -> bool>(
    stored: &L, incumbent: Option<&L>, same: F, one: CustodyStep, other: CustodyStep,
)
    requires
        incumbent matches Some(incumbent) ==> cma_core_store::rules::answers_once_for(same, stored, incumbent),
        custody_step_rule(stored, incumbent, same, one),
        custody_step_rule(stored, incumbent, same, other),
    ensures one == other,
{
}

proof fn an_unknown_lease_has_one_answer<F: FnOnce() -> bool>(stored: bool, owned: bool, served: F, one: bool, other: bool)
    requires
        stored && owned ==> cma_core_store::rules::answers_once(served),
        lease_confirmation_rule(stored, owned, served, one),
        lease_confirmation_rule(stored, owned, served, other),
    ensures one == other,
{
}

}
