use cma_conversation_domain::feedback::{FeedbackReason, FeedbackReasonRequest, MessageVote};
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
