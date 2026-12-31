use cma_conversation_domain::message_feedback::{
    feedback_comment_fits, feedback_reasons_distinct, feedback_request_id_valid,
    same_feedback_reason, FeedbackDetails, FeedbackReason, FeedbackReasonRefusal,
    FeedbackReasonRequest, FeedbackVersionExhausted, MessageVote,
};
use serde_json::json;

const LAST_VERSION: u64 = 9_007_199_254_740_991;
const REASONS: [FeedbackReason; 6] = [
    FeedbackReason::Inaccurate,
    FeedbackReason::Unanswered,
    FeedbackReason::UnusableSteps,
    FeedbackReason::Incomplete,
    FeedbackReason::Unclear,
    FeedbackReason::Other,
];

fn request(expected_version: u64, request_id: &str) -> FeedbackReasonRequest {
    FeedbackReasonRequest {
        expected_version,
        request_id: request_id.into(),
        reasons: vec![FeedbackReason::Unclear],
        comment: "Which step comes first?".into(),
    }
}

fn down(version: u64) -> FeedbackDetails {
    FeedbackDetails {
        vote: Some(MessageVote::Down),
        version,
        ..FeedbackDetails::default()
    }
}

fn at(time: &str) -> String {
    time.to_owned()
}

#[test]
fn a_changed_vote_clears_reasons_and_advances_the_version_once() {
    let saved = down(1).with_reasons(&request(1, "r-1"), at("t2")).unwrap();
    assert_eq!(
        saved.with_vote(Some(MessageVote::Down), at("t3")).unwrap(),
        saved
    );
    let up = saved.with_vote(Some(MessageVote::Up), at("t3")).unwrap();
    assert_eq!(
        up,
        FeedbackDetails {
            vote: Some(MessageVote::Up),
            version: 3,
            updated_at: Some("t3".into()),
            ..FeedbackDetails::default()
        }
    );
    let last = down(LAST_VERSION - 1).with_vote(None, at("t")).unwrap();
    assert_eq!(last.version, LAST_VERSION);
    for version in [LAST_VERSION, u64::MAX] {
        assert_eq!(
            down(version).with_vote(None, at("t")),
            Err(FeedbackVersionExhausted)
        );
        assert_eq!(
            down(version).with_reasons(&request(version, "r"), at("t")),
            Err(FeedbackReasonRefusal::Exhausted(FeedbackVersionExhausted))
        );
    }
}

#[test]
fn an_exact_retry_replays_and_every_other_repeat_conflicts() {
    let first = request(1, "r-1");
    let saved = down(1).with_reasons(&first, at("t2")).unwrap();
    assert_eq!(saved.version, 2);
    assert_eq!(saved.reasons, first.reasons);
    assert_eq!(saved.comment, first.comment);
    assert_eq!(saved.updated_at.as_deref(), Some("t2"));
    assert_eq!(saved.last_request.as_ref(), Some(&first));
    assert_eq!(saved.with_reasons(&first, at("t9")).unwrap(), saved);

    let conflict = Err(FeedbackReasonRefusal::Conflict);
    let changed = FeedbackReasonRequest {
        comment: "Other".into(),
        ..first.clone()
    };
    assert_eq!(saved.with_reasons(&changed, at("t9")), conflict);
    assert_eq!(saved.with_reasons(&request(2, "r-1"), at("t9")), conflict);
    assert_eq!(saved.with_reasons(&request(1, "r-2"), at("t9")), conflict);
    assert_eq!(saved.with_reasons(&request(3, "r-2"), at("t9")), conflict);
    let moved = FeedbackDetails {
        version: 5,
        ..saved.clone()
    };
    assert_eq!(moved.with_reasons(&first, at("t9")), conflict);
    assert_eq!(
        saved
            .with_reasons(&request(2, "r-2"), at("t3"))
            .unwrap()
            .version,
        3
    );

    for vote in [None, Some(MessageVote::Up)] {
        let other = FeedbackDetails {
            vote,
            ..saved.clone()
        };
        assert_eq!(other.with_reasons(&first, at("t9")), conflict);
    }
}

#[test]
fn invalid_requests_are_refused_before_the_vote_is_read() {
    for id in ["", "a b", "a/b", "é", &"a".repeat(129)] {
        assert!(!feedback_request_id_valid(id), "{id:?}");
        assert_eq!(
            FeedbackDetails::default().with_reasons(&request(0, id), at("t")),
            Err(FeedbackReasonRefusal::Invalid)
        );
    }
    for id in ["a", "Az09-_.:", &"a".repeat(128)] {
        assert!(feedback_request_id_valid(id), "{id:?}");
    }
    assert!(feedback_comment_fits(&"预".repeat(500)));
    assert!(!feedback_comment_fits(&"a".repeat(501)));
    assert!(feedback_reasons_distinct(&[]));
    assert!(feedback_reasons_distinct(&REASONS));
    for (index, left) in REASONS.into_iter().enumerate() {
        assert!(!feedback_reasons_distinct(&[
            left,
            REASONS[(index + 1) % 6],
            left
        ]));
        for (other, right) in REASONS.into_iter().enumerate() {
            assert_eq!(same_feedback_reason(left, right), index == other);
        }
    }
}

#[test]
fn stored_feedback_keeps_its_field_names_and_older_shape() {
    let legacy: FeedbackDetails = serde_json::from_value(json!({"vote": "down"})).unwrap();
    assert_eq!(legacy, down(0));
    let saved = legacy.with_reasons(&request(0, "r-1"), at("t1")).unwrap();
    let request = json!({
        "expected_version": 0, "request_id": "r-1",
        "reasons": ["unclear"], "comment": "Which step comes first?"
    });
    assert_eq!(
        serde_json::to_value(&saved).unwrap(),
        json!({
            "vote": "down", "version": 1, "reasons": ["unclear"],
            "comment": "Which step comes first?", "updated_at": "t1", "last_request": request
        })
    );
    assert_eq!(
        serde_json::to_value(REASONS).unwrap(),
        json!([
            "inaccurate",
            "unanswered",
            "unusable_steps",
            "incomplete",
            "unclear",
            "other"
        ])
    );
    assert!(serde_json::from_value::<FeedbackDetails>(json!({"vote": "up", "extra": 1})).is_err());
}
