use cma_core_store::agent_worker_store::work_claim::rules::*;
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn later(until: &u8, now: &u8) -> (later: bool)
    ensures later == (*until > *now),
{
    *until > *now
}

fn is_three(error: &u8) -> (same: bool)
    ensures same == (*error == 3),
{
    *error == 3
}

fn a_retry_needs_the_authority_of_its_member() {
    proof { reveal_strlit("m"); reveal_strlit("nn"); }
    let held = retry_held(true, "m", "m");
    let ended = retry_held(false, "m", "m");
    let other = retry_held(true, "nn", "m");
    assert(held && !ended && !other); // checks wait_retry_authority_rule with work_claim_client::a_retry_needs_the_authority_of_its_member in work_claim::a_retry_needs_the_authority_of_its_member
}

fn a_retry_stays_on_its_own_agent() {
    proof { reveal_strlit("m"); reveal_strlit("nn"); }
    let same = retry_placed(Some("m"), "m");
    let other = retry_placed(Some("nn"), "m");
    let unplaced = retry_placed(None, "m");
    assert(same && !other && !unplaced); // checks wait_retry_agent_rule with work_claim_client::a_retry_stays_on_its_own_agent in work_claim::a_retry_stays_on_its_own_agent
}

fn a_retry_runs_in_the_placement_of_its_member() {
    proof { reveal_strlit("m"); reveal_strlit("nn"); }
    let own = retry_placement("m", 4, "m");
    let other = retry_placement("nn", 4, "m");
    assert(own == Some(4u64) && other is None); // checks wait_retry_placement_rule with work_claim_client::a_retry_runs_in_the_placement_of_its_member in work_claim::a_retry_runs_in_the_placement_of_its_member
}

fn a_startup_is_not_claimed_as_work() {
    proof { reveal_strlit("start_agent"); reveal_strlit("turn"); }
    let startup = starts(Some("start_agent"));
    let turn = starts(Some("turn"));
    let none = starts(None);
    assert(startup && !turn && !none); // checks work_startup_row_rule with work_claim_client::a_startup_is_not_claimed_as_work in work_claim::a_startup_is_not_claimed_as_work
}

fn only_an_active_park_holds_its_work() {
    let parked = park_holds(true, true);
    let ended = park_holds(true, false);
    let unnamed = park_holds(false, true);
    let free = park_holds(false, false);
    assert(parked && !ended && !unnamed && !free); // checks work_parked_rule with work_claim_client::only_an_active_park_holds_its_work in work_claim::only_an_active_park_holds_its_work
}

fn a_retired_adoption_is_read_again() {
    let again = read_again(true, true);
    let kept = read_again(false, true);
    let unused = read_again(true, false);
    assert(again && !kept && !unused); // checks work_retired_adoption_rule with work_claim_client::a_retired_adoption_is_read_again in work_claim::a_retired_adoption_is_read_again
}

fn a_live_lease_holds_its_work() {
    let live = work_held(Some(&6u8), &5u8, later);
    let ended = work_held(Some(&5u8), &5u8, later);
    let unheld = work_held(None, &5u8, later);
    assert(live && !ended && !unheld); // checks work_lease_held_rule with work_claim_client::a_live_lease_holds_its_work in work_claim::a_live_lease_holds_its_work
}

fn only_a_ready_agent_is_claimed() {
    let due = claimable(AgentStatus::Ready, false, true);
    let stopping = claimable(AgentStatus::Ready, true, true);
    let early = claimable(AgentStatus::Ready, false, false);
    let working = claimable(AgentStatus::Working, false, true);
    assert(due && !stopping && !early && !working); // checks work_claimable_rule with work_claim_client::only_a_ready_agent_is_claimed in work_claim::only_a_ready_agent_is_claimed
}

fn a_claim_writes_the_next_revision() {
    let next = next_revision(7);
    let last = next_revision(u64::MAX);
    assert(next == Some(8u64) && last is None); // checks work_claim_revision_rule with work_claim_client::a_claim_writes_the_next_revision in work_claim::a_claim_writes_the_next_revision
}

fn only_a_conflict_is_tried_again() {
    let claimed = claim_end::<u8>(Ok(true), is_three);
    let refused = claim_end::<u8>(Ok(false), is_three);
    let again = claim_end(Err(3u8), is_three);
    let failed = claim_end(Err(4u8), is_three);
    assert(claimed is Claimed && refused is Refused && again is Again && failed == ClaimEnd::Failed(4u8)); // checks work_claim_end_rule with work_claim_client::only_a_conflict_is_tried_again in work_claim::only_a_conflict_is_tried_again
}

/// The same inputs have one answer.
proof fn work_held_has_one_answer<T, Call2: FnOnce(&T, &T) -> bool>(
    until: Option<&T>, now: &T, later: Call2, one: bool, other: bool,
)
    requires
        until matches Some(until) ==> cma_core_store::rules::answers_one_result_for(later, until, now),
        work_lease_held_rule(until, now, later, one),
        work_lease_held_rule(until, now, later, other),
    ensures
        one == other,
{
}

/// The same inputs have one answer.
proof fn claim_end_has_one_answer<E, Call1: FnOnce(&E) -> bool>(
    written: Result<bool, E>, conflicts: Call1, one: ClaimEnd<E>, other: ClaimEnd<E>,
)
    requires
        written matches Err(error) ==> cma_core_store::rules::answers_one_result_to(conflicts, &error),
        work_claim_end_rule(written, conflicts, one),
        work_claim_end_rule(written, conflicts, other),
    ensures
        one == other,
{
}

}
