use cma_core_store::{
    operation_rules::displaced_lease_rules::{lease_selected, LeaseRow},
    sandbox_transactions::{operation_claim_rules::ClaimPolicy, operation_step_rules::*},
};
use cma_sandbox_domain::{lease::LeaseObservation, OpExecPhase};
use vstd::prelude::*;

verus! {

fn only_a_named_member_ends() {
    proof { reveal_strlit(""); reveal_strlit("a"); }
    let nobody = member_end("");
    let end = member_end("a");
    assert(nobody is None && end is Some && end->Some_0.member@ == "a"@ && end->Some_0.expired@ == "expires_at"@); // checks member_end_rule with operation_step_rules_client::only_a_named_member_ends in operation_step_rules::only_a_named_member_ends
}

fn a_renewal_is_read_back_after_one_write() {
    let live = RenewalFacts { phase: OpExecPhase::Executing, held_ms: 50, deadline_ms: 90, renewed_ms: Some(Some(70)), written: None };
    let writes = renewal_step(&live);
    let ended = renewal_step(&RenewalFacts { renewed_ms: Some(None), ..live });
    let last = renewal_step(&RenewalFacts { held_ms: 90, renewed_ms: Some(Some(110)), ..live });
    let bounded = renewal_step(&RenewalFacts { renewed_ms: Some(Some(110)), ..live });
    let lost = renewal_step(&RenewalFacts { written: Some(false), ..live });
    let read = renewal_step(&RenewalFacts { written: Some(true), ..live });
    assert(writes == RenewalStep::Write(70) && ended is Mismatch && last is AtDeadline && bounded == RenewalStep::Write(90) && lost is Mismatch && read == RenewalStep::ReadBack(70)); // checks owned_renewal_step_rule with operation_step_rules_client::a_renewal_is_read_back_after_one_write in operation_step_rules::a_renewal_is_read_back_after_one_write
}

fn an_unanswered_marker_is_read_back() {
    let refused = lost_dispatch_step(false, Some(Ok::<u8, u16>(7)));
    let first = lost_dispatch_step::<u8, u16>(true, None);
    let known = lost_dispatch_step(true, Some(Ok::<u8, u16>(7)));
    let unknown = lost_dispatch_step(true, Some(Err::<u8, u16>(9)));
    assert(refused is Superseded && first is Write && known == LostDispatchStep::<u8, u16>::Answer(7) && unknown == LostDispatchStep::<u8, u16>::ReadBack(9)); // checks lost_dispatch_step_rule with operation_step_rules_client::an_unanswered_marker_is_read_back in operation_step_rules::an_unanswered_marker_is_read_back
}

fn a_claim_stops_after_five_aborts() {
    let policy = claim_run(false, false, 0, None::<u8>);
    let custody = claim_run(true, false, 0, None::<u8>);
    let first = claim_run(true, true, 0, None::<u8>);
    let fifth = claim_run(true, true, 4, Some(7u8));
    let stopped = claim_run(true, true, 5, Some(7u8));
    assert(policy is Superseded && custody is InvalidCustody && first == ClaimRun::<u8>::Attempt { repeated: false } && fifth == ClaimRun::<u8>::Attempt { repeated: true } && stopped == ClaimRun::GiveUp(7u8)); // checks claim_run_rule with operation_step_rules_client::a_claim_stops_after_five_aborts in operation_step_rules::a_claim_stops_after_five_aborts
}

fn a_claim_waits_for_the_next_retry() {
    let ended = claimable_lease(ClaimPolicy::Expired, 60, 90);
    let dead = claimable_lease(ClaimPolicy::TerminatedOwner, 60, 90);
    assert(ended.until_ms == 60 && ended.ended_by_ms == Some(90i64) && dead.ended_by_ms is None && dead.retry_by_ms == 90); // checks claimable_lease_rule with operation_step_rules_client::a_claim_waits_for_the_next_retry in operation_step_rules::a_claim_waits_for_the_next_retry
}

fn a_stuck_lease_is_refused_before_its_epoch() {
    let both = claim_successor(None::<u8>, Err::<u64, u16>(9));
    let epoch = claim_successor(Some(7u8), Err::<u64, u16>(9));
    let next = claim_successor(Some(7u8), Ok::<u64, u16>(4));
    assert(both == Err::<(u8, u64), NoSuccessor<u16>>(NoSuccessor::Lease) && epoch == Err::<(u8, u64), NoSuccessor<u16>>(NoSuccessor::Epoch(9)) && next == Ok::<(u8, u64), NoSuccessor<u16>>((7, 4))); // checks claim_successor_rule with operation_step_rules_client::a_stuck_lease_is_refused_before_its_epoch in operation_step_rules::a_stuck_lease_is_refused_before_its_epoch
}

fn a_missing_result_is_not_handed_over() {
    let same = handed_result(true, true);
    let missing = handed_result(false, true);
    let other = handed_result(true, false);
    assert(same && !missing && !other); // checks handed_result_rule with operation_step_rules_client::a_missing_result_is_not_handed_over in operation_step_rules::a_missing_result_is_not_handed_over
}

fn a_release_needs_the_same_sandbox_state(lease: &LeaseObservation<'_>, Ghost(row): Ghost<LeaseRow>, Ghost(now_ms): Ghost<int>) {
    let held = held_sandbox_lease("sandbox", 7, "reviving", lease, 3);
    assert(held.shard == 7 && held.status@ == "reviving"@ && (lease_selected(held.lease, row, now_ms) ==> row.row == "sandbox"@ && row.fence == 3 && now_ms < row.until_ms)); // checks held_sandbox_lease_rule with operation_step_rules_client::a_release_needs_the_same_sandbox_state in operation_step_rules::a_release_needs_the_same_sandbox_state
}

}
