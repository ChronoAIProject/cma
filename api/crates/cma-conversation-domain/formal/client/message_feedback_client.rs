use cma_conversation_domain::message_feedback::{
    feedback_comment_fits, feedback_next_version, feedback_reason_step, feedback_reasons_distinct,
    feedback_request_id_valid, same_feedback_reason, FeedbackReason, FeedbackReasonStep, MessageVote,
};

verus! {

pub fn check_feedback_comment(at_limit: &str, over_limit: &str)
    requires at_limit@.len() == 500, over_limit@.len() == 501,
{
    let last = feedback_comment_fits(at_limit);
    let excess = feedback_comment_fits(over_limit);
    assert(last && !excess); // checks feedback_comment_rule with check_feedback_comment in message_feedback::invalid_requests_are_refused_before_the_vote_is_read
}

pub fn check_feedback_request_id(plain: &str, value: &str, long: &str)
    requires
        plain.spec_bytes().len() == 128,
        forall |i: int| 0 <= i < 128 ==> 0x61 <= #[trigger] plain.spec_bytes()[i] <= 0x7a,
        value.spec_bytes().len() == 5,
        long.spec_bytes().len() == 129,
{
    let longest = feedback_request_id_valid(plain);
    let valid = feedback_request_id_valid(value);
    let too_long = feedback_request_id_valid(long);
    assert((valid ==> value.spec_bytes()[2] != 0x2f && value.spec_bytes()[4] != 0x20) && longest && !too_long); // checks feedback_request_id_rule with check_feedback_request_id in message_feedback::invalid_requests_are_refused_before_the_vote_is_read
}

pub fn check_feedback_reasons(reasons: &[FeedbackReason]) {
    let distinct = feedback_reasons_distinct(reasons);
    let pair = feedback_reasons_distinct(&[FeedbackReason::Unclear, FeedbackReason::Other]);
    assert((distinct && reasons@.len() == 3 ==> reasons@[0] != reasons@[2]) && pair); // checks feedback_reasons_rule with check_feedback_reasons in message_feedback::invalid_requests_are_refused_before_the_vote_is_read
}

pub fn check_same_feedback_reason(reason: FeedbackReason) {
    let same = same_feedback_reason(reason, reason);
    let other = same_feedback_reason(FeedbackReason::Inaccurate, FeedbackReason::Unanswered);
    assert(same && !other); // checks same_feedback_reason_rule with check_same_feedback_reason in message_feedback::invalid_requests_are_refused_before_the_vote_is_read
}

pub fn check_feedback_next_version() {
    let first = feedback_next_version(0);
    let last = feedback_next_version(9_007_199_254_740_990);
    let exhausted = feedback_next_version(9_007_199_254_740_991);
    assert(first == Some(1u64) && last == Some(9_007_199_254_740_991u64) && exhausted is None); // checks feedback_next_version_rule with check_feedback_next_version in message_feedback::a_changed_vote_clears_reasons_and_advances_the_version_once
}

pub fn check_feedback_reason_step() {
    let down = Some(MessageVote::Down);
    let saved = feedback_reason_step(down, 4, 4, false, false);
    let replayed = feedback_reason_step(down, 5, 4, true, true);
    let superseded = feedback_reason_step(down, 6, 4, true, true);
    let reused = feedback_reason_step(down, 4, 4, false, true);
    let upvoted = feedback_reason_step(Some(MessageVote::Up), 5, 4, true, true);
    let exhausted = feedback_reason_step(down, u64::MAX, u64::MAX, false, false);
    assert(saved == FeedbackReasonStep::Save(5) && replayed is Replay && superseded is Conflict && reused is Conflict && upvoted is Conflict && exhausted is Exhausted); // checks feedback_reason_step_rule with check_feedback_reason_step in message_feedback::an_exact_retry_replays_and_every_other_repeat_conflicts
}

}
