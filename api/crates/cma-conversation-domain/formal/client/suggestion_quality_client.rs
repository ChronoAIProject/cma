use cma_conversation_domain::bounded_scalar_count;
use cma_conversation_domain::suggestion_quality::{
    suggestion_admitted, suggestion_asks_several, suggestion_count_fits, suggestion_evidence_fits,
    suggestion_is_new, suggestion_output_fits, suggestion_text_shape, SuggestionClaims,
};

verus! {

pub fn check_bounded_scalar_count(short: &str, long: &str)
    requires short@.len() == 3, long@.len() == 9,
{
    let all = bounded_scalar_count(short, 4);
    let bounded = bounded_scalar_count(long, 4);
    assert(all == 3 && bounded == 4); // checks bounded_scalar_count_rule with check_bounded_scalar_count in suggestion_quality::evidence_is_quoted_from_the_goal_or_answer_within_its_bounds
}

pub fn check_suggestion_output(at_limit: &str, over_limit: &str)
    requires at_limit.spec_bytes().len() == 4096, over_limit.spec_bytes().len() == 4097,
{
    let last = suggestion_output_fits(at_limit);
    let excess = suggestion_output_fits(over_limit);
    assert(last && !excess); // checks suggestion_output_rule with check_suggestion_output in suggestion_quality::responses_are_refused_before_their_suggestions_are_judged
}

pub fn check_suggestion_count() {
    let none = suggestion_count_fits(0);
    let last = suggestion_count_fits(3);
    let excess = suggestion_count_fits(4);
    assert(none && last && !excess); // checks suggestion_count_rule with check_suggestion_count in suggestion_quality::responses_are_refused_before_their_suggestions_are_judged
}

pub fn check_suggestion_evidence(short: &str, quoted: &str, long: &str)
    requires
        short@.len() == 3,
        quoted@.len() == 4, quoted.spec_bytes().len() == 240,
        long.spec_bytes().len() == 241,
{
    let too_short = suggestion_evidence_fits(short);
    let fits = suggestion_evidence_fits(quoted);
    let too_long = suggestion_evidence_fits(long);
    assert(!too_short && fits && !too_long); // checks suggestion_evidence_rule with check_suggestion_evidence in suggestion_quality::evidence_is_quoted_from_the_goal_or_answer_within_its_bounds
}

pub fn check_suggestion_text_shape(plain: &str, text: &str, long: &str)
    requires
        plain@.len() == 8, !plain@[0].is_whitespace(), !plain@[7].is_whitespace(),
        forall |i: int| 0 <= i < 8 ==> 'a' <= #[trigger] plain@[i] <= 'z',
        long@.len() == 181,
{
    let shortest = suggestion_text_shape(plain);
    let fits = suggestion_text_shape(text);
    let too_long = suggestion_text_shape(long);
    assert((fits ==> 8 <= text@.len() <= 180 && !text@[0].is_whitespace() && !text@.last().is_whitespace() && text@[3] != '\n' && text@[3] != '\u{85}') && shortest && !too_long); // checks suggestion_text_shape_rule with check_suggestion_text_shape in suggestion_quality::suggestion_text_keeps_its_length_edges_and_controls
}

pub fn check_suggestion_asks_several() {
    let compared = suggestion_asks_several(false, 1, true, true);
    let paired = suggestion_asks_several(false, 1, true, false);
    let questions = suggestion_asks_several(false, 2, false, true);
    let joined = suggestion_asks_several(true, 0, false, true);
    assert(!compared && paired && questions && joined); // checks suggestion_several_rule with check_suggestion_asks_several in suggestion_quality::refused_claims_keep_their_original_terms
}

pub fn check_suggestion_admitted(claims: SuggestionClaims) {
    let admitted = suggestion_admitted(true, true, claims);
    let ungrounded = suggestion_admitted(false, true, claims);
    let malformed = suggestion_admitted(true, false, claims);
    assert(admitted == !(claims.generic || claims.several || claims.resource || claims.unsupported_number || claims.personal) && !ungrounded && !malformed); // checks suggestion_admitted_rule with check_suggestion_admitted in suggestion_quality::every_claim_alone_refuses_a_grounded_suggestion
}

pub fn check_suggestion_is_new(key: &str, first: String, second: String)
    requires first@ != key@,
{
    let ghost repeated = second@ == key@;
    let mut accepted = Vec::new();
    accepted.push(first);
    let new = suggestion_is_new(key, accepted.as_slice());
    accepted.push(second);
    let after = suggestion_is_new(key, accepted.as_slice());
    assert(accepted@[0]@ != key@ && (accepted@[1]@ == key@) == repeated);
    assert(new && after == !repeated); // checks suggestion_is_new_rule with check_suggestion_is_new in suggestion_quality::admitted_suggestions_keep_order_and_drop_repeats
}

}
