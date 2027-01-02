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
        owner: TurnOwner::Person("owner"),
        response: None,
        target: Some(5),
        dispatched_turn: None,
    };
    let source = SourceRecord {
        command: "prompt",
        agent: "agent",
        owner: TurnOwner::Person("owner"),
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
            owner: TurnOwner::Person("other"),
            ..source
        },
        SourceRecord {
            owner: TurnOwner::Organization("owner"),
            ..source
        },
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

#[test]
fn cancel_requires_the_exact_live_conversation() {
    let target = TurnDispatch {
        agent: "agent",
        conversation: "conversation",
        generation: 2,
        turn: 3,
        operation: 8,
    };
    let operation = ObservedOperation {
        sequence: 8,
        turn: 3,
        generation: 2,
        dispatch_fenced: true,
    };
    let current = TurnSnapshot {
        agent: "agent",
        conversation: Some("conversation"),
        generation: Some(2),
        turn: Some(3),
        stop_requested: false,
        agent_live: true,
        capturing: false,
        parent_active: true,
        operation: Some(operation),
    };
    assert!(turn_send_allowed(target, current));
    for snapshot in [
        TurnSnapshot {
            agent: "other",
            ..current
        },
        TurnSnapshot {
            conversation: Some("other"),
            ..current
        },
        TurnSnapshot {
            conversation: None,
            ..current
        },
        TurnSnapshot {
            generation: Some(3),
            ..current
        },
        TurnSnapshot {
            generation: None,
            ..current
        },
        TurnSnapshot {
            turn: Some(4),
            ..current
        },
        TurnSnapshot {
            turn: None,
            ..current
        },
        TurnSnapshot {
            stop_requested: true,
            ..current
        },
        TurnSnapshot {
            agent_live: false,
            ..current
        },
        TurnSnapshot {
            parent_active: false,
            ..current
        },
        TurnSnapshot {
            capturing: true,
            ..current
        },
        TurnSnapshot {
            operation: None,
            ..current
        },
    ] {
        assert!(!turn_send_allowed(target, snapshot));
    }
    for changed in [
        ObservedOperation {
            sequence: 9,
            ..operation
        },
        ObservedOperation {
            generation: 1,
            ..operation
        },
        ObservedOperation {
            turn: 4,
            ..operation
        },
        ObservedOperation {
            dispatch_fenced: false,
            ..operation
        },
    ] {
        assert!(!turn_send_allowed(
            target,
            TurnSnapshot {
                operation: Some(changed),
                ..current
            }
        ));
    }
}

#[test]
fn bind_checks_generation_before_the_turn_and_never_starts_one() {
    use BindDecision::*;
    let item = ProposedBind {
        last_sequence: 7,
        mutation_generation: 2,
        appended_at: "time",
        current_turn: Some(3),
        next_turn: Some(3),
        target: Some(3),
        operation: ObservedOperation {
            sequence: 8,
            turn: 3,
            generation: 2,
            dispatch_fenced: true,
        },
        fenced_at: "time",
        starts_turn: false,
    };
    assert_eq!(turn_bind(item), Bind);
    assert_eq!(
        turn_bind(ProposedBind {
            last_sequence: u64::MAX,
            ..item
        }),
        Corrupt
    );
    assert_eq!(
        turn_bind(ProposedBind {
            last_sequence: 5,
            mutation_generation: 1,
            ..item
        }),
        Conflict
    );
    assert_eq!(
        turn_bind(ProposedBind {
            current_turn: None,
            mutation_generation: 1,
            ..item
        }),
        WrongGeneration
    );
    assert_eq!(
        turn_bind(ProposedBind {
            current_turn: None,
            starts_turn: true,
            ..item
        }),
        WrongTurn
    );
    assert_eq!(
        turn_bind(ProposedBind {
            target: None,
            ..item
        }),
        WrongTurn
    );
    assert_eq!(
        turn_bind(ProposedBind {
            next_turn: None,
            ..item
        }),
        Conflict
    );
    assert_eq!(
        turn_bind(ProposedBind {
            appended_at: "later",
            ..item
        }),
        Conflict
    );
    assert_eq!(
        turn_bind(ProposedBind {
            starts_turn: true,
            ..item
        }),
        Conflict
    );
    let operation = ObservedOperation {
        dispatch_fenced: false,
        ..item.operation
    };
    assert_eq!(turn_bind(ProposedBind { operation, ..item }), Conflict);
}
