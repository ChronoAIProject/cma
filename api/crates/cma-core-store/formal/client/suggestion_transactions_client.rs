use cma_core_store::suggestions::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn check_claimable(strategy: &str) {
    let due = claimable(strategy, 9);
    assert(due.strategy@ == strategy@ && due.waiting@ == "pending"@ && due.held@ == "running"@ && due.ended_by == 9); // checks claimable_rule with check_claimable in suggestion_transactions::a_held_suggestion_is_found_at_its_deadline
}

fn check_claim_owners() {
    let everyone = claim_owners(None);
    let nobody = claim_owners(Some(0));
    let listed = claim_owners(Some(1));
    assert(everyone is Everyone && nobody is Nobody && listed is Listed); // checks claim_owners_rule with check_claim_owners in suggestion_transactions::only_admitted_owners_have_their_suggestions_claimed
}

fn check_claim_selection(first: u64, found: u64) {
    let repeated = claim_selection(Some(first), found);
    let fresh = claim_selection(None, found);
    assert(repeated == first && fresh == found); // checks claim_selection_rule with check_claim_selection in suggestion_transactions::a_repeated_claim_stays_with_its_first_suggestion
}

type End = SuggestionEnd<u8, u16, u32>;
type Next = SuggestionNext<u8, u16, u32>;

fn check_suggestion_next(stored: u8, refusal: u16, error: u32) {
    let kept = suggestion_next(End::Kept { unaborted: None });
    let open = suggestion_next(End::Kept { unaborted: Some(error) });
    let refused = suggestion_next(End::Refused(refusal));
    assert(kept == Next::Answer(None) && open == Next::Unavailable(error) && refused == Next::Refuse(refusal));
    let again = suggestion_next(End::Driver { transient: true, error });
    let broken = suggestion_next(End::Driver { transient: false, error });
    assert(again is Again && broken == Next::Unavailable(error));
    let written = suggestion_next(End::Sent(stored, CommitResolution::Committed));
    let retry = suggestion_next(End::Sent(stored, CommitResolution::Retry(error)));
    let failed = suggestion_next(End::Sent(stored, CommitResolution::Failed(error)));
    let unknown = suggestion_next(End::Sent(stored, CommitResolution::Unknown(error)));
    assert(written == Next::Answer(Some(stored)) && retry is Again && failed == Next::Unavailable(error) && unknown == Next::Unavailable(error)); // checks suggestion_next_rule with check_suggestion_next in suggestion_transactions::only_an_acknowledged_commit_is_an_answer
}

fn check_suggestion_still_claimed() {
    let own = suggestion_still_claimed(true, true);
    let other = suggestion_still_claimed(true, false);
    let ended = suggestion_still_claimed(false, true);
    assert(own && !other && !ended); // checks suggestion_still_claimed_rule with check_suggestion_still_claimed in suggestion_transactions::only_the_running_claim_takes_a_result
}

fn check_suggestion_agent_fence() {
    let largest = i64::MAX as u64;
    let read = suggestion_agent_fence(largest, Some(4));
    let beyond = suggestion_agent_fence(largest + 1, Some(4));
    let missing = suggestion_agent_fence(9, None);
    assert(read == Ok::<_, ParentFenceRefusal>((i64::MAX, 4u64)));
    assert(beyond == Err::<(i64, u64), _>(ParentFenceRefusal::InvalidRevision) && missing == Err::<(i64, u64), _>(ParentFenceRefusal::MissingGeneration)); // checks suggestion_agent_fence_rule with check_suggestion_agent_fence in suggestion_transactions::an_agent_is_fenced_at_its_read_revision
}

fn check_suggestion_has_result() {
    let result = suggestion_has_result(true, true);
    let empty = suggestion_has_result(true, false);
    let failed = suggestion_has_result(false, true);
    assert(result && !empty && !failed); // checks suggestion_has_result_rule with check_suggestion_has_result in suggestion_context::only_a_ready_result_names_its_sandbox
}

}
