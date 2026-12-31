use cma_conversation_domain::feedback::{
    next_feedback_version, plan_feedback_reasons, plan_feedback_vote, same_feedback_reasons,
    valid_feedback_request, FeedbackReason, FeedbackReasonPlan, FeedbackReasonRequest,
    FeedbackVotePlan, MessageVote,
};
use serde_json::json;

#[test]
fn retained_feedback_values_keep_their_wire_tags_and_defaults() {
    for (vote, wire) in [(MessageVote::Up, "up"), (MessageVote::Down, "down")] {
        assert_eq!(serde_json::to_value(vote).unwrap(), json!(wire));
    }
    let request: FeedbackReasonRequest = serde_json::from_value(json!({
        "expected_version": 4,
        "request_id": "reason:4",
        "reasons": ["inaccurate", "unanswered", "unusable_steps", "incomplete", "unclear", "other"]
    }))
    .unwrap();
    assert_eq!(request.expected_version, 4);
    assert_eq!(request.request_id, "reason:4");
    assert_eq!(request.comment, "");
    assert_eq!(
        request.reasons,
        [
            FeedbackReason::Inaccurate,
            FeedbackReason::Unanswered,
            FeedbackReason::UnusableSteps,
            FeedbackReason::Incomplete,
            FeedbackReason::Unclear,
            FeedbackReason::Other,
        ],
    );
    assert!(serde_json::from_value::<FeedbackReasonRequest>(json!({
        "expected_version": 4, "request_id": "reason:4", "reasons": [], "extra": true
    }))
    .is_err());
}

fn request() -> FeedbackReasonRequest {
    FeedbackReasonRequest {
        expected_version: 7,
        request_id: "feedback:7-a._".into(),
        reasons: vec![FeedbackReason::Incomplete, FeedbackReason::Unclear],
        comment: "The steps are unclear.".into(),
    }
}

#[test]
fn reason_request_limits_preserve_the_wire_contract() {
    let mut input = request();
    input.comment = "é".repeat(500);
    input.request_id = "a".repeat(128);
    assert!(valid_feedback_request(&input));
    input.comment.push('é');
    assert!(!valid_feedback_request(&input));
    input.comment.clear();
    input.request_id.push('a');
    assert!(!valid_feedback_request(&input));
    input.request_id = "a/7".into();
    assert!(!valid_feedback_request(&input));
    input.request_id = "a:7".into();
    input.reasons.push(FeedbackReason::Incomplete);
    assert!(!valid_feedback_request(&input));
}

#[test]
fn reason_replay_requires_exact_prior_request_and_down_vote() {
    use FeedbackReasonPlan::{Conflict, Invalid, Replace, Replay, VersionExhausted};
    let previous = request();
    let down = Some(MessageVote::Down);
    assert_eq!(
        plan_feedback_reasons(down, 7, None, &previous),
        Replace { version: 8 }
    );
    assert_eq!(
        plan_feedback_reasons(down, 8, Some(&previous), &previous),
        Replay
    );
    assert_eq!(
        plan_feedback_reasons(Some(MessageVote::Up), 8, Some(&previous), &previous),
        Conflict
    );
    let mut changed = previous.clone();
    changed.reasons.reverse();
    assert!(!same_feedback_reasons(&previous.reasons, &changed.reasons));
    assert_eq!(
        plan_feedback_reasons(down, 8, Some(&previous), &changed),
        Conflict
    );
    changed.request_id.clear();
    assert_eq!(
        plan_feedback_reasons(None, 8, Some(&previous), &changed),
        Invalid
    );
    changed.request_id = "next".into();
    changed.expected_version = 9_007_199_254_740_991;
    assert_eq!(
        plan_feedback_reasons(down, changed.expected_version, None, &changed),
        VersionExhausted
    );
}

#[test]
fn a_vote_replaces_only_when_changed_and_the_version_can_advance() {
    use FeedbackVotePlan::{Keep, Replace, VersionExhausted};
    use MessageVote::{Down, Up};

    for (previous, requested, revision, expected) in [
        (None, None, u64::MAX, Keep),
        (Some(Up), Some(Up), u64::MAX, Keep),
        (Some(Down), Some(Down), u64::MAX, Keep),
        (Some(Down), Some(Up), 0, Replace { version: 1 }),
        (
            Some(Down),
            None,
            9_007_199_254_740_990,
            Replace {
                version: 9_007_199_254_740_991,
            },
        ),
        (None, Some(Down), 9_007_199_254_740_991, VersionExhausted),
        (Some(Up), None, u64::MAX, VersionExhausted),
    ] {
        assert_eq!(plan_feedback_vote(previous, requested, revision), expected);
    }
    assert_eq!(
        next_feedback_version(9_007_199_254_740_990),
        Some(9_007_199_254_740_991)
    );
    assert_eq!(next_feedback_version(9_007_199_254_740_991), None);
}

#[test]
fn each_vote_reports_its_direction() {
    assert!(MessageVote::Up.is_up());
    assert!(!MessageVote::Down.is_up());
}
