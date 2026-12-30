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
