use cma_conversation_domain::feedback::{
    next_feedback_version, plan_feedback_reasons, plan_feedback_vote, same_feedback_reasons,
    valid_feedback_request, FeedbackReason, FeedbackReasonPlan, FeedbackReasonRequest,
    FeedbackVotePlan, MessageVote,
};
use vstd::prelude::*;
use vstd::string::{is_ascii, is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_feedback_version(current: u64) {
    let actual = next_feedback_version(current);
    let first = next_feedback_version(0);
    let last = next_feedback_version(9_007_199_254_740_990);
    let exhausted = next_feedback_version(9_007_199_254_740_991);
    let overflow = next_feedback_version(u64::MAX);
    let ghost successor = actual is Some ==> (
        actual->Some_0 > current && actual->Some_0 as int - current as int == 1);
    assert(successor && first == Some(1) && last == Some(9_007_199_254_740_991) && exhausted is None && overflow is None); // checks feedback_version_rule with feedback_client::check_feedback_version in feedback::a_vote_replaces_only_when_changed_and_the_version_can_advance
}

pub fn check_vote_change(current: Option<MessageVote>, requested: Option<MessageVote>, version: u64) {
    let actual = plan_feedback_vote(current, requested, version);
    let unchanged = plan_feedback_vote(Some(MessageVote::Down), Some(MessageVote::Down), u64::MAX);
    let clear = plan_feedback_vote(Some(MessageVote::Down), None, 7);
    let exhausted = plan_feedback_vote(None, Some(MessageVote::Up), 9_007_199_254_740_991);
    assert(((actual is Keep) == (current == requested)) && unchanged is Keep && clear == (FeedbackVotePlan::Replace { version: 8 }) && exhausted is VersionExhausted); // checks vote_change_rule with feedback_client::check_vote_change in feedback::a_vote_replaces_only_when_changed_and_the_version_can_advance
}

pub fn check_feedback_request(request: &FeedbackReasonRequest) {
    let accepted = valid_feedback_request(request);
    let exact = FeedbackReasonRequest {
        expected_version: 7,
        request_id: "a".to_owned(),
        reasons: Vec::new(),
        comment: String::new(),
    };
    let valid = valid_feedback_request(&exact);
    let empty = FeedbackReasonRequest {
        expected_version: 7,
        request_id: String::new(),
        reasons: Vec::new(),
        comment: String::new(),
    };
    let empty_key = valid_feedback_request(&empty);
    proof {
        reveal_strlit("a");
        assert(is_ascii("a"));
        is_ascii_spec_bytes("a");
        assert("a".spec_bytes() =~= seq![b'a']);
    }
    assert((accepted ==> (request.comment@.len() <= 500 && request.reasons@.len() <= 6)) && valid && !empty_key); // checks feedback_request_rule with feedback_client::check_feedback_request in feedback::reason_request_limits_preserve_the_wire_contract
}

pub fn check_feedback_reason_order(left: &[FeedbackReason], right: &[FeedbackReason]) {
    use FeedbackReason::{Inaccurate, Other};
    let accepted = same_feedback_reasons(left, right);
    let exact = same_feedback_reasons(&[Inaccurate, Other], &[Inaccurate, Other]);
    let swapped = same_feedback_reasons(&[Inaccurate, Other], &[Other, Inaccurate]);
    let ghost ordered = left@.len() == right@.len() && forall |i: int|
        #![trigger left@[i]]
        0 <= i < left@.len() ==> left@[i] == right@[i];
    assert((accepted ==> ordered) && exact && !swapped); // checks feedback_reason_order_rule with feedback_client::check_feedback_reason_order in feedback::reason_replay_requires_exact_prior_request_and_down_vote
}

pub fn check_feedback_reason_plan(request: &FeedbackReasonRequest) {
    let retained = FeedbackReasonRequest {
        expected_version: 7,
        request_id: "a".to_owned(),
        reasons: Vec::new(),
        comment: String::new(),
    };
    let replay = plan_feedback_reasons(Some(MessageVote::Down), 8, Some(&retained), &retained);
    let replaced = plan_feedback_reasons(Some(MessageVote::Down), 7, None, &retained);
    let wrong_vote = plan_feedback_reasons(Some(MessageVote::Up), 8, Some(&retained), &retained);
    let no_vote = plan_feedback_reasons(None, 0, None, request);
    proof {
        reveal_strlit("a");
        assert(is_ascii("a"));
        is_ascii_spec_bytes("a");
        assert("a".spec_bytes() =~= seq![b'a']);
    }
    assert(replay is Replay && replaced == (FeedbackReasonPlan::Replace { version: 8 }) && wrong_vote is Conflict && (no_vote is Invalid || no_vote is Conflict)); // checks feedback_reason_plan_rule with feedback_client::check_feedback_reason_plan in feedback::reason_replay_requires_exact_prior_request_and_down_vote
}

pub fn check_vote_direction() {
    let up = MessageVote::Up.is_up();
    let down = MessageVote::Down.is_up();
    assert(up && !down); // checks vote_direction_rule with feedback_client::check_vote_direction in feedback::each_vote_reports_its_direction
}

}
