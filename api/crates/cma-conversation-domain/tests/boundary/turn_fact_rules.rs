use cma_conversation_domain::retained_text::{valid_retained_model, valid_retained_native_id};
use cma_conversation_domain::turn_fact_rules::{
    final_turn_answer, validate_turn_fact_evidence, TurnFactEvidence, TurnFactOutcome,
    TurnFactPositions, TurnFactValidation,
};

fn evidence() -> TurnFactEvidence<'static> {
    TurnFactEvidence {
        positions: TurnFactPositions {
            turn: 3,
            through: 8,
            generation: 2,
            usage_turn: Some(3),
            usage: Some(7),
            previous: Some(1),
            owner: Some(2),
            first_assistant: Some(5),
            last_message: Some((5, true)),
            metadata: Some(4),
            terminal: Some(6),
            first_gap: None,
            lost_frames: 0,
            source_completed: true,
            outcome: TurnFactOutcome::Completed,
        },
        response_usage_turn: Some(3),
        response_usage_sequence: Some(8),
        approval_change_sequence: Some(5),
        prewrite_failure_sequence: None,
        conversation_id: " native ",
        model: Some("A B"),
        started_at: "2026-08-23T01:02:03Z",
    }
}

#[test]
fn turn_facts_keep_response_before_turn_refusals() {
    use TurnFactValidation::{ResponseOutOfInterval, TurnOutOfInterval, Valid};

    assert_eq!(validate_turn_fact_evidence(evidence()), Valid);
    let unstamped = TurnFactEvidence {
        started_at: "yesterday",
        ..evidence()
    };
    assert_eq!(validate_turn_fact_evidence(unstamped), TurnOutOfInterval);
    let both = TurnFactEvidence {
        approval_change_sequence: Some(6),
        ..unstamped
    };
    assert_eq!(validate_turn_fact_evidence(both), ResponseOutOfInterval);
    let last = evidence().positions;
    for positions in [
        TurnFactPositions {
            generation: 0,
            ..last
        },
        TurnFactPositions {
            owner: Some(3),
            ..last
        },
        TurnFactPositions {
            last_message: Some((6, true)),
            ..last
        },
        TurnFactPositions {
            terminal: Some(9),
            ..last
        },
        TurnFactPositions {
            lost_frames: 1,
            ..last
        },
        TurnFactPositions {
            source_completed: false,
            ..last
        },
        TurnFactPositions {
            outcome: TurnFactOutcome::Active,
            ..last
        },
    ] {
        let changed = TurnFactEvidence {
            positions,
            ..evidence()
        };
        assert_eq!(validate_turn_fact_evidence(changed), TurnOutOfInterval);
    }
    // Response evidence names its own turn, so it refuses before a zero turn does.
    let zero = TurnFactEvidence {
        positions: TurnFactPositions { turn: 0, ..last },
        ..evidence()
    };
    assert_eq!(validate_turn_fact_evidence(zero), ResponseOutOfInterval);
    let unanswered = TurnFactEvidence {
        response_usage_turn: None,
        response_usage_sequence: None,
        ..zero
    };
    assert_eq!(validate_turn_fact_evidence(unanswered), TurnOutOfInterval);
    assert!(!valid_retained_native_id(" \n"));
    assert!(!valid_retained_native_id(&"a".repeat(513)));
    assert!(valid_retained_native_id(&"a".repeat(512)));
    assert!(valid_retained_model(None));
    assert!(!valid_retained_model(Some("A ")));
    assert!(!valid_retained_model(Some("A\u{85}B")));
    assert!(!valid_retained_model(Some(&"a".repeat(257))));
    assert_eq!(final_turn_answer(true, 0, Some((5, true, true))), Some(5));
    assert_eq!(final_turn_answer(true, 0, Some((5, false, true))), None);
    assert_eq!(final_turn_answer(true, 1, Some((5, true, true))), None);
}
