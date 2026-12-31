use cma_conversation_domain::title_custody::{
    title_candidate, title_claim_plan, title_completion_plan, title_effect_live, title_effect_permits, title_effect_unknown,
    title_effect_write, title_search, valid_title_page, HeldTitle, LiveTitleClaim, TitleClaimPlan, TitleCompletion,
    TitleCompletionPlan, TitleEffectHold, TitleEffectWrite, TitleSearch, TitleWork,
};
use cma_conversation_domain::title_effect_claim::{
    title_effect_matches_claim, title_retry_multiplier, TitleClaimIdentity,
};
use cma_conversation_domain::title_transcript::{
    title_transcript_step, TitleTranscriptEvent, TitleTranscriptPrefix, TitleTranscriptStep,
};
use cma_conversation_domain::title_effect_intent::{
    valid_title_effect_agent, valid_title_effect_fields, valid_title_holder, TitleEffectFields,
};
use vstd::string::{is_ascii, is_ascii_spec_bytes};

verus! {

pub fn check_title_effect_unknown() {
    let unknown = title_effect_unknown(TitleEffectHold::Unknown);
    let unresolved = title_effect_unknown(TitleEffectHold::Unresolved);
    let accepted = title_effect_unknown(TitleEffectHold::Accepted);
    assert(unknown && unresolved && !accepted); // checks title_effect_unknown_rule with check_title_effect_unknown in title_custody::an_unknown_effect_only_permits_the_fallback
}

pub fn check_title_effect_permits(effect: TitleEffectHold) {
    let own = title_effect_permits(TitleEffectHold::Accepted, true, false, true);
    let other = title_effect_permits(TitleEffectHold::Accepted, true, false, false);
    let generated = title_effect_permits(TitleEffectHold::Unresolved, true, false, true);
    let fallback = title_effect_permits(TitleEffectHold::Unresolved, false, true, false);
    let any = title_effect_permits(TitleEffectHold::Untracked, true, false, false);
    assert(own && !other && !generated && fallback && any); // checks title_effect_permits_rule with check_title_effect_permits in title_custody::an_unknown_effect_only_permits_the_fallback
}

fn open_work(title: HeldTitle, effect: TitleEffectHold, attempts: u32) -> (work: TitleWork)
    ensures work == (TitleWork { title, effect, transcript: true, settled: false, due: true, attempts }),
{
    TitleWork { title, effect, transcript: true, settled: false, due: true, attempts }
}

pub fn check_title_candidate() {
    let missing = title_candidate(open_work(HeldTitle::Missing, TitleEffectHold::Unknown, 0));
    let retried = title_candidate(open_work(HeldTitle::Fallback, TitleEffectHold::Ready, 1));
    let unknown = title_candidate(open_work(HeldTitle::Fallback, TitleEffectHold::Unknown, 0));
    let named = title_candidate(open_work(HeldTitle::Final, TitleEffectHold::Ready, 0));
    assert(missing && retried && !unknown && !named); // checks title_candidate_rule with check_title_candidate in title_custody::candidates_have_a_finished_turn_and_open_work
}

pub fn check_title_claim_plan(work: TitleWork, live: LiveTitleClaim) {
    let any = title_claim_plan(work, live, 3);
    let first = title_claim_plan(open_work(HeldTitle::Missing, TitleEffectHold::Ready, 0), LiveTitleClaim::None, 3);
    let spent = title_claim_plan(open_work(HeldTitle::Fallback, TitleEffectHold::Ready, 3), LiveTitleClaim::None, 3);
    let accepted = title_claim_plan(open_work(HeldTitle::Fallback, TitleEffectHold::Accepted, 3), LiveTitleClaim::None, 3);
    let held = title_claim_plan(open_work(HeldTitle::Missing, TitleEffectHold::Ready, 1), LiveTitleClaim::Other, 3);
    let ghost single = any is Generate || any is FallbackOnly ==> live is None && work.transcript;
    assert(single && first == (TitleClaimPlan::Generate { attempts: 1 }) && spent is FallbackOnly && accepted == (TitleClaimPlan::Generate { attempts: 3 }) && held is Refuse); // checks title_claim_plan_rule with check_title_claim_plan in title_custody::one_live_claim_holds_title_authority
}

fn completion(effect: TitleEffectHold, held: bool, claim_generates: bool, generated: bool) -> (request: TitleCompletion)
    ensures request == (TitleCompletion {
        title: HeldTitle::Fallback, effect, completed: false, held, claim_expired: false, claim_generates,
        claim_terminal: false, generated, fallback: !generated, same_title: true,
    }),
{
    TitleCompletion {
        title: HeldTitle::Fallback, effect, completed: false, held, claim_expired: false, claim_generates,
        claim_terminal: false, generated, fallback: !generated, same_title: true,
    }
}

pub fn check_title_completion_plan() {
    let generated = title_completion_plan(completion(TitleEffectHold::Accepted, true, true, true));
    let fallback = title_completion_plan(completion(TitleEffectHold::Unresolved, true, false, false));
    let successor = title_completion_plan(completion(TitleEffectHold::Accepted, false, true, true));
    let unknown = title_completion_plan(completion(TitleEffectHold::Unresolved, true, true, false));
    let barred = title_completion_plan(completion(TitleEffectHold::Untracked, true, false, true));
    assert(generated == (TitleCompletionPlan::Store { settled: true }) && fallback == (TitleCompletionPlan::Store { settled: false }) && successor is Refuse && unknown is Refuse && barred is Refuse); // checks title_completion_plan_rule with check_title_completion_plan in title_custody::only_the_held_claim_stores_a_permitted_title
}

pub fn check_title_effect_live() {
    let live = title_effect_live(true, true, false, HeldTitle::Fallback);
    let expired = title_effect_live(true, true, true, HeldTitle::Missing);
    let named = title_effect_live(true, true, false, HeldTitle::Final);
    let successor = title_effect_live(true, false, false, HeldTitle::Missing);
    assert(live && !expired && !named && !successor); // checks title_effect_live_rule with check_title_effect_live in title_custody::an_effect_is_retained_once_for_its_intent
}

pub fn check_title_effect_write() {
    let begun = title_effect_write(TitleEffectHold::Ready, false, false, false, true);
    let accepted = title_effect_write(TitleEffectHold::Unresolved, true, true, false, true);
    let repeated = title_effect_write(TitleEffectHold::Accepted, true, true, true, false);
    let replaced = title_effect_write(TitleEffectHold::Accepted, true, true, false, true);
    let foreign = title_effect_write(TitleEffectHold::Unresolved, false, true, false, true);
    assert(begun is Retain && accepted is Retain && repeated is Replay && replaced is Refuse && foreign is Refuse); // checks title_effect_write_rule with check_title_effect_write in title_custody::an_effect_is_retained_once_for_its_intent
}

pub fn check_title_search(turn: u64) {
    let whole = title_search(false, Some(turn));
    let after = title_search(true, Some(turn));
    let waiting = title_search(true, None);
    assert(whole is WholeLog && after == TitleSearch::AfterTurn(turn) && waiting is NotYet); // checks title_search_rule with check_title_search in title_custody::the_setup_turn_never_names_the_agent
}

pub fn check_title_page() {
    let full = valid_title_page(200, 200, false);
    let empty = valid_title_page(0, 200, false);
    let beyond = valid_title_page(201, 200, false);
    let blank = valid_title_page(10, 200, true);
    assert(full && !empty && !beyond && !blank); // checks title_page_rule with check_title_page in title_custody::a_title_page_is_bounded
}

pub fn check_title_effect_claim(
    intent: TitleClaimIdentity<u64>, claim: TitleClaimIdentity<Option<u64>>, generate: bool,
) {
    let actual = title_effect_matches_claim(intent, claim, generate);
    let source = TitleClaimIdentity {
        agent: "agent", holder: "holder", token: "token", acquired_ms: 10u64, expires_ms: 45010u64,
    };
    let retained = TitleClaimIdentity {
        agent: "agent", holder: "holder", token: "token",
        acquired_ms: Some(10u64), expires_ms: Some(45010u64),
    };
    let accepted = title_effect_matches_claim(source, retained, true);
    let wrong_token = title_effect_matches_claim(source, TitleClaimIdentity { token: "other", ..retained }, true);
    let wrong_expiry = title_effect_matches_claim(source, TitleClaimIdentity { expires_ms: Some(45011), ..retained }, true);
    let missing_acquisition = title_effect_matches_claim(source, TitleClaimIdentity { acquired_ms: None, ..retained }, true);
    let fallback = title_effect_matches_claim(source, retained, false);
    proof {
        reveal_strlit("token");
        reveal_strlit("other");
    }
    assert((actual ==> generate && claim.agent@ == intent.agent@ && claim.holder@ == intent.holder@ && claim.token@ == intent.token@ && claim.acquired_ms == Some(intent.acquired_ms) && claim.expires_ms == Some(intent.expires_ms)) && accepted && !wrong_token && !wrong_expiry && !missing_acquisition && !fallback); // checks title_effect_claim_rule with check_title_effect_claim in title_effect_claim::title_effect_requires_the_original_generation_claim
}

pub fn check_title_retry(attempts: u32) {
    let actual = title_retry_multiplier(attempts);
    let before = title_retry_multiplier(0);
    let first = title_retry_multiplier(1);
    let second = title_retry_multiplier(2);
    let third = title_retry_multiplier(3);
    let maximum = title_retry_multiplier(u32::MAX);
    assert((attempts >= 3 ==> actual == 4) && before == 1 && first == 1 && second == 2 && third == 4 && maximum == 4); // checks title_retry_rule with check_title_retry in title_effect_claim::title_retry_preserves_original_delay_at_every_edge
}

pub fn check_title_transcript_step(prefix: TitleTranscriptPrefix, event: TitleTranscriptEvent) {
    let actual = title_transcript_step(prefix, event);
    let before = TitleTranscriptPrefix { turn: Some(3), owner: Some("owner"), assistant: Some("old") };
    let next = title_transcript_step(before, TitleTranscriptEvent::Assistant("new"));
    let complete = title_transcript_step(before, TitleTranscriptEvent::Complete(3));
    let foreign = title_transcript_step(before, TitleTranscriptEvent::Complete(4));
    let repeated_owner = title_transcript_step(before, TitleTranscriptEvent::Owner("other"));
    let unsuccessful = title_transcript_step(before, TitleTranscriptEvent::Unsuccessful);
    assert((actual matches TitleTranscriptStep::Complete { turn, .. } ==> prefix.turn == Some(turn)) && (next matches TitleTranscriptStep::Continue(state) && state.assistant matches Some(text) && text@ == "new"@) && (complete matches TitleTranscriptStep::Complete { turn: 3, owner, assistant } && owner@ == "owner"@ && assistant@ == "old"@) && foreign is Refuse && repeated_owner is Refuse && unsuccessful is Refuse); // checks title_transcript_step_rule with check_title_transcript_step in title_transcript::title_transcript_requires_owner_and_latest_assistant_on_exact_completed_turn
}

fn title_fields(expires_ms: u64, digests_valid: bool) -> (fields: TitleEffectFields<'static>)
    ensures fields == (TitleEffectFields {
        holder: "x", claim_token: "x", strategy: "x", turn_sequence: 1, acquired_ms: 7, expires_ms, digests_valid,
    }),
{
    TitleEffectFields { holder: "x", claim_token: "x", strategy: "x", turn_sequence: 1, acquired_ms: 7, expires_ms, digests_valid }
}

proof fn one_letter()
    ensures "x".spec_bytes().len() == 1, "".spec_bytes().len() == 0, "x"@.len() == 1, "x"@[0] == 'x', !'x'.is_whitespace(), ""@.len() == 0,
{
    reveal_strlit("x");
    reveal_strlit("");
    assert(is_ascii("x") && is_ascii(""));
    is_ascii_spec_bytes("x");
    is_ascii_spec_bytes("");
    assert("x".spec_bytes() =~= seq![b'x']);
    assert("".spec_bytes() =~= Seq::<u8>::empty());
}

pub fn check_title_effect_agent() {
    let valid = valid_title_effect_agent("x");
    let empty = valid_title_effect_agent("");
    proof { one_letter(); }
    assert(valid && !empty); // checks title_effect_agent_rule with check_title_effect_agent in title_effect_claim::title_effect_intent_requires_both_digests_and_exact_claim_window
}

pub fn check_title_holder() {
    let valid = valid_title_holder("x");
    let empty = valid_title_holder("");
    proof { one_letter(); }
    assert(valid && !empty); // checks title_holder_rule with check_title_holder in title_effect_claim::title_effect_intent_requires_both_digests_and_exact_claim_window
}

pub fn check_title_effect_fields() {
    let exact = valid_title_effect_fields(title_fields(45007, true), 45000);
    let early = valid_title_effect_fields(title_fields(45006, true), 45000);
    let unsigned = valid_title_effect_fields(title_fields(45007, false), 45000);
    proof { one_letter(); }
    assert(exact && !early && !unsigned); // checks title_effect_fields_rule with check_title_effect_fields in title_effect_claim::title_effect_intent_requires_both_digests_and_exact_claim_window
}

}
