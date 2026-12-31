use cma_core_store::segment_indexed_capture::rules::*;

#[test]
fn binding_must_match_agent_and_captured_head() {
    assert!(bound_turn("agent-a", "agent-a", 8, 8));
    assert!(!bound_turn("agent-a", "agent-a", 9, 8));
    assert!(!bound_turn("agent-a", "agent-b", 8, 8));
}

#[test]
fn tool_must_match_the_call_and_its_turn() {
    assert!(tool_identity("tool-a", "tool-a", 5, 5));
    assert!(!tool_identity("tool-a", "tool-a", 5, 6));
    assert!(!tool_identity("tool-a", "tool-b", 5, 5));
}

#[test]
fn checkpoint_is_bound_to_the_complete_capture_anchor() {
    let captured = CapturedAnchor {
        through: 8,
        active_turn: Some(5),
        generation: Some(3),
        conversation: Some("thread"),
    };
    let stored = CheckpointAnchor {
        through: 8,
        active_turn: Some(5),
        generation: 3,
        conversation: "thread",
    };
    assert!(checkpoint_anchor(captured, stored));
    for wrong in [
        CapturedAnchor {
            through: 9,
            ..captured
        },
        CapturedAnchor {
            active_turn: None,
            ..captured
        },
        CapturedAnchor {
            generation: Some(4),
            ..captured
        },
        CapturedAnchor {
            conversation: None,
            ..captured
        },
        CapturedAnchor {
            conversation: Some("other"),
            ..captured
        },
    ] {
        assert!(!checkpoint_anchor(wrong, stored));
    }
}

#[test]
fn interval_uses_only_successors_without_wrapping() {
    assert_eq!(
        capture_interval(7, 9),
        Some(CaptureInterval { first: 8, last: 9 })
    );
    assert_eq!(
        capture_interval(u64::MAX - 1, u64::MAX),
        Some(CaptureInterval {
            first: u64::MAX,
            last: u64::MAX,
        })
    );
    assert_eq!(capture_interval(u64::MAX, u64::MAX), None);
    assert_eq!(capture_interval(9, 8), None);
}

#[test]
fn open_text_read_uses_captured_utf8_byte_length() {
    assert_eq!(capture_text_read(None), None);
    assert_eq!(capture_text_read(Some(0)), None);
    assert_eq!(capture_text_read(Some(2)), Some(2));
    assert!(capture_text_matches(2, "é".as_bytes()));
    assert!(!capture_text_matches(2, b"a"));
    assert!(!capture_text_matches(2, "éa".as_bytes()));
}

#[test]
fn checkpoint_validation_error_precedes_anchor_mismatch() {
    let head = CapturedAnchor {
        through: 10,
        active_turn: Some(5),
        generation: Some(3),
        conversation: Some("thread"),
    };
    let stale = CheckpointAnchor {
        through: 9,
        active_turn: Some(5),
        generation: 3,
        conversation: "thread",
    };
    assert_eq!(
        checkpoint_gate(Err("original validation error"), head, stale),
        Err(CheckpointRejection::Invalid("original validation error")),
    );
    assert_eq!(
        checkpoint_gate(Ok::<(), &str>(()), head, stale),
        Err(CheckpointRejection::AnchorMismatch),
    );
    assert_eq!(
        checkpoint_gate(
            Ok::<(), &str>(()),
            head,
            CheckpointAnchor {
                through: 10,
                ..stale
            }
        ),
        Ok(()),
    );
}

#[test]
fn either_capture_head_coordinate_can_regress() {
    assert!(capture_head_regressed(7, 10, 8, 9));
    assert!(capture_head_regressed(7, 10, 6, 11));
    assert!(!capture_head_regressed(7, 10, 7, 10));
    assert!(!capture_head_regressed(7, 10, 8, 11));
    assert!(capture_head_regressed(u64::MAX, u64::MAX, 0, u64::MAX));
}

#[test]
fn only_an_anchored_checkpoint_releases_its_original_text() {
    let original = String::from("original café");
    let captured = CapturedAnchor {
        through: 10,
        active_turn: Some(5),
        generation: Some(3),
        conversation: Some("thread"),
    };
    for refusal in [
        CheckpointRejection::Invalid("invalid checkpoint"),
        CheckpointRejection::AnchorMismatch,
    ] {
        let outcome = capture_published_text(
            captured,
            &original,
            |value, head| {
                assert!(std::ptr::eq(value, &original));
                assert_eq!(head.through, captured.through);
                Err(refusal)
            },
            |_| -> Option<&str> { panic!("refused checkpoint must not supply text") },
        );
        assert!(outcome.is_err());
    }
    let retained = capture_published_text(
        captured,
        &original,
        |_, _| Ok::<(), CheckpointRejection<&str>>(()),
        |value| {
            assert!(std::ptr::eq(value, &original));
            Some(value.as_str())
        },
    );
    assert_eq!(retained, Ok(Some("original café")));
    let absent = capture_published_text(
        captured,
        &original,
        |_, _| Ok::<(), CheckpointRejection<&str>>(()),
        |_| None::<&str>,
    );
    assert_eq!(absent, Ok(None));
}
