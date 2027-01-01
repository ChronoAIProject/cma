use cma_sandbox_domain::suggestion::*;
use vstd::prelude::*;

verus! {

pub fn check_suggestion_claim() {
    let waiting = SuggestionClaim {
        state: SuggestionState::Pending, deadline_ms: None, created_at_ms: 1_000, current: true, supported: true,
    };
    let fresh = suggestion_claim(waiting, 121_000);
    let early = suggestion_claim(waiting, 0);
    let old = suggestion_claim(waiting, 121_001);
    let passed = suggestion_claim(SuggestionClaim { current: false, ..waiting }, 1_000);
    let other = suggestion_claim(SuggestionClaim { supported: false, ..waiting }, 1_000);
    assert(fresh is Generate && early is Generate && old is Expire && passed is Expire && other is Expire);
    let held = SuggestionClaim { state: SuggestionState::Running, deadline_ms: Some(5_000), ..waiting };
    let running = suggestion_claim(held, 4_999);
    let interrupted = suggestion_claim(held, 5_000);
    let unbounded = suggestion_claim(SuggestionClaim { deadline_ms: None, ..held }, 5_000);
    let settled = suggestion_claim(SuggestionClaim { state: SuggestionState::Settled, ..held }, 5_000);
    assert(running is Keep && interrupted is Interrupt && unbounded is Keep && settled is Keep); // checks suggestion_claim_rule with check_suggestion_claim in a_suggestion_is_generated_once_while_it_is_fresh
}

pub fn check_suggestion_result() {
    let passed = suggestion_result(false, true);
    let running = suggestion_result(true, false);
    let finished = suggestion_result(true, true);
    assert(passed is Expired && running is WithoutReplies && finished is WithReplies); // checks suggestion_result_rule with check_suggestion_result in only_a_finished_suggestion_to_the_last_answer_shows_replies
}

}
