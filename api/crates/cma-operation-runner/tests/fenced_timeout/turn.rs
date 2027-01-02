use cma_operation_runner::fenced_timeout::turn_rules::*;

#[test]
fn claim_preserves_stored_deadlines_and_refuses_equality() {
    use ClaimWindow::*;
    // The memory path can retain a later supplied deadline.
    assert_eq!(
        turn_claim_window(Some(100), Some(110), Some(140)),
        LeaseDeadline
    );
    // The Mongo path can supply a deadline capped at five seconds.
    assert_eq!(
        turn_claim_window(Some(100), Some(110), Some(105)),
        QueueDeadline
    );
    assert_eq!(
        turn_claim_window(Some(100), Some(110), Some(103)),
        QueueDeadline
    );
    assert_eq!(
        turn_claim_window(Some(104), Some(105), Some(105)),
        QueueDeadline
    );
    assert_eq!(turn_claim_window(Some(105), Some(115), Some(105)), Expired);
    assert_eq!(turn_claim_window(Some(106), Some(116), Some(105)), Expired);
    assert_eq!(turn_claim_window(Some(100), Some(110), None), LeaseDeadline);
    assert_eq!(turn_claim_window(None, Some(110), Some(105)), QueueDeadline);
    assert_eq!(turn_claim_window(Some(105), None, Some(105)), Expired);
}

#[test]
fn retained_control_binds_one_message_and_turn() {
    let binding = ControlBinding {
        command: "interrupt",
        response_command: "prompt",
        response: "reply",
        turn: 5,
    };
    let control = ControlRecord {
        command: "interrupt",
        agent: "agent",
        response: None,
        target: Some(5),
        dispatched_turn: None,
    };
    let source = SourceRecord {
        command: "prompt",
        agent: "agent",
        response: Some("reply"),
        message: true,
        dispatched_turn: Some(5),
    };
    assert!(turn_binding_matches(binding, control, source));
    assert!(turn_binding_matches(
        binding,
        ControlRecord {
            dispatched_turn: Some(5),
            ..control
        },
        source,
    ));
    for other in [
        SourceRecord {
            command: "other",
            ..source
        },
        SourceRecord {
            agent: "other",
            ..source
        },
        SourceRecord {
            response: Some("other"),
            ..source
        },
        SourceRecord {
            dispatched_turn: Some(6),
            ..source
        },
        SourceRecord {
            dispatched_turn: None,
            ..source
        },
        SourceRecord {
            message: false,
            ..source
        },
    ] {
        assert!(!turn_binding_matches(binding, control, other));
    }
    for other in [
        ControlRecord {
            target: None,
            ..control
        },
        ControlRecord {
            dispatched_turn: Some(6),
            ..control
        },
        ControlRecord {
            response: Some("other"),
            ..control
        },
        ControlRecord {
            command: "other",
            ..control
        },
    ] {
        assert!(!turn_binding_matches(binding, other, source));
    }
}
