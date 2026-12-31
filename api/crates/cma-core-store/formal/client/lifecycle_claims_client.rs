use cma_core_store::agent_lifecycle_operations::rules::*;
use vstd::prelude::*;

verus! {

fn a_takeover_names_its_exact_claim() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let exact = takeover_claim(1, "a", "a");
    let other = takeover_claim(1, "a", "bb");
    let none = takeover_claim(0, "a", "a");
    assert(exact && !other && !none); // checks lifecycle_takeover_claim_rule with lifecycle_claims_client::a_takeover_names_its_exact_claim in lifecycle_claims::a_takeover_names_its_exact_claim
}

fn a_token_holds_only_its_stored_claim() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let held = claim_held(Some(("a", 2)), true, Some(("a", 2)));
    let holder = claim_held(Some(("a", 2)), true, Some(("bb", 2)));
    let fence = claim_held(Some(("a", 2)), true, Some(("a", 3)));
    let token = claim_held(Some(("a", 2)), false, Some(("a", 2)));
    let unnamed = claim_held(None, true, Some(("a", 2)));
    let empty = claim_held(Some(("a", 2)), true, None);
    assert(held && !holder && !fence && !token && !unnamed && !empty); // checks lifecycle_held_rule with lifecycle_claims_client::a_token_holds_only_its_stored_claim in lifecycle_claims::a_token_holds_only_its_stored_claim
}

fn a_seal_writes_exactly_one_operation() {
    let one = claim_sealed(1);
    let none = claim_sealed(0);
    let two = claim_sealed(2);
    assert(one && !none && !two); // checks lifecycle_sealed_rule with lifecycle_claims_client::a_seal_writes_exactly_one_operation in lifecycle_claims::a_seal_needs_the_live_claim_of_its_owner
}

fn each_scan_claims_its_own_operations() {
    let connection = claim_scope(true);
    let work = claim_scope(false);
    assert(connection is Connection && work is Work); // checks lifecycle_scope_rule with lifecycle_claims_client::each_scan_claims_its_own_operations in lifecycle_claims::each_scan_claims_its_own_operations
}

fn a_search_without_a_holder_ends() {
    let none = holders_left(0);
    let one = holders_left(1);
    assert(!none && one); // checks lifecycle_holders_rule with lifecycle_claims_client::a_search_without_a_holder_ends in lifecycle_claims::a_search_without_a_holder_ends
}

fn a_member_takes_nothing_over_from_itself() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let other = takeover_allowed("a", "bb", 9223372036854775806);
    let same = takeover_allowed("a", "a", 1);
    let full = takeover_allowed("a", "bb", 9223372036854775807);
    assert(other && !same && !full); // checks lifecycle_takeover_rule with lifecycle_claims_client::a_member_takes_nothing_over_from_itself in lifecycle_claims::a_member_takes_nothing_over_from_itself
}

fn a_lost_takeover_is_superseded() {
    let applied = takeover_outcome(true);
    let superseded = takeover_outcome(false);
    assert(applied@ == "applied"@ && superseded@ == "superseded"@); // checks lifecycle_outcome_rule with lifecycle_claims_client::a_lost_takeover_is_superseded in lifecycle_claims::a_takeover_replaces_only_the_claim_that_was_read
}

fn a_claim_needs_a_named_member() {
    let empty = claim_member(0);
    let named = claim_member(1);
    assert(!empty && named); // checks lifecycle_member_rule with lifecycle_claims_client::a_claim_needs_a_named_member in lifecycle_claims::a_claim_needs_a_named_member
}

fn a_takeover_counts_from_the_compared_fence() {
    let exact = fence_source(Some(7));
    let imported = fence_source(None);
    assert(exact == FenceSource::Exact(7) && imported is Imported); // checks lifecycle_fence_rule with lifecycle_claims_client::a_takeover_counts_from_the_compared_fence in lifecycle_claims::a_claim_counts_attempts_and_fence
}

fn only_the_current_version_is_read() {
    let current = operation_version(1);
    let older = operation_version(0);
    let newer = operation_version(2);
    assert(current && !older && !newer); // checks lifecycle_version_rule with lifecycle_claims_client::only_the_current_version_is_read in lifecycle_winner::another_version_is_refused
}

fn another_request_gets_no_answer() {
    proof { reveal_strlit("a"); reveal_strlit("bb"); }
    let same = same_request("a", "a");
    let other = same_request("a", "bb");
    assert(same && !other); // checks lifecycle_request_rule with lifecycle_claims_client::another_request_gets_no_answer in lifecycle_winner::only_the_same_request_is_answered
}

fn an_invisible_winner_is_refused() {
    let found = visible_winner(Some(7u8));
    let none = visible_winner(None::<u8>);
    assert(found == Ok::<u8, NotVisible>(7u8) && none is Err); // checks lifecycle_winner_rule with lifecycle_claims_client::an_invisible_winner_is_refused in lifecycle_winner::a_winner_is_read_at_the_time_of_its_loser
}

}
