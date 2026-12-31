use cma_conversation_domain::dispatch_evidence::{
    deadline_ends_command, deadline_settles_checkpoint, dispatch_is_open, dispatch_turn_is_current,
    holds_fenced_operation, holds_first_dispatch, may_hold_unpublished_open,
    message_follows_control, valid_interrupting_message, valid_steering_binding, DispatchMark,
    OpeningStage, SteeringRecord,
};

const MARK: DispatchMark = DispatchMark {
    operation: 6,
    turn: 4,
    generation: 2,
};

fn other_marks() -> [DispatchMark; 3] {
    [
        DispatchMark {
            operation: 7,
            ..MARK
        },
        DispatchMark { turn: 5, ..MARK },
        DispatchMark {
            generation: 3,
            ..MARK
        },
    ]
}

#[test]
fn a_dispatch_belongs_to_the_active_turn() {
    assert!(dispatch_turn_is_current(MARK, Some(4), Some(2), true));
    assert!(!dispatch_turn_is_current(MARK, Some(5), Some(2), true));
    assert!(!dispatch_turn_is_current(MARK, None, Some(2), true));
    assert!(!dispatch_turn_is_current(MARK, Some(4), Some(3), true));
    assert!(!dispatch_turn_is_current(MARK, Some(4), None, true));
    assert!(!dispatch_turn_is_current(MARK, Some(4), Some(2), false));
}

#[test]
fn only_the_fenced_operation_may_be_written() {
    assert!(holds_fenced_operation(MARK, Some(MARK), true));
    assert!(!holds_fenced_operation(MARK, Some(MARK), false));
    assert!(!holds_fenced_operation(MARK, None, true));
    for other in other_marks() {
        assert!(!holds_fenced_operation(MARK, Some(other), true));
    }
}

#[test]
fn input_needs_a_live_agent_and_an_active_parent() {
    for bits in 0..16u8 {
        let [live, stopping, parent, capturing] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        assert_eq!(
            dispatch_is_open(live, stopping, parent, capturing),
            bits == 5
        );
    }
}

#[test]
fn a_first_message_keeps_its_fence_and_turn() {
    assert!(holds_first_dispatch(MARK, Some((6, Some(4)))));
    for other in [
        None,
        Some((6, None)),
        Some((6, Some(5))),
        Some((7, Some(4))),
    ] {
        assert!(!holds_first_dispatch(MARK, other));
    }
}

#[test]
fn a_steering_message_names_its_own_command() {
    let record = SteeringRecord {
        own_command: true,
        response: false,
        operation: 6,
        turn: 4,
        target: Some(4),
        same_time: true,
        older_than_agent: false,
    };
    assert!(valid_steering_binding(record, 6));
    assert!(!valid_steering_binding(record, 7));
    for other in [
        SteeringRecord {
            own_command: false,
            ..record
        },
        SteeringRecord {
            response: true,
            ..record
        },
        SteeringRecord {
            turn: 6,
            target: Some(6),
            ..record
        },
        SteeringRecord {
            target: Some(3),
            ..record
        },
        SteeringRecord {
            target: None,
            ..record
        },
        SteeringRecord {
            same_time: false,
            ..record
        },
        SteeringRecord {
            older_than_agent: true,
            ..record
        },
    ] {
        assert!(!valid_steering_binding(other, 6));
    }
}

#[test]
fn an_interrupting_message_follows_its_interrupt() {
    assert_eq!(message_follows_control(4, 5), Some(true));
    assert_eq!(message_follows_control(4, 4), Some(false));
    assert_eq!(message_follows_control(4, 6), Some(false));
    assert_eq!(message_follows_control(u64::MAX, 0), None);
}

#[test]
fn an_interrupting_message_waits_for_the_interrupted_turn() {
    assert!(valid_interrupting_message(true, true, true, Some(4), 4));
    assert!(!valid_interrupting_message(false, true, true, Some(4), 4));
    assert!(!valid_interrupting_message(true, false, true, Some(4), 4));
    assert!(!valid_interrupting_message(true, true, false, Some(4), 4));
    assert!(!valid_interrupting_message(true, true, true, Some(3), 4));
    assert!(!valid_interrupting_message(true, true, true, None, 4));
}

#[test]
fn only_a_first_open_may_be_unpublished() {
    use OpeningStage::{Ended, Other, Starting};
    assert!(may_hold_unpublished_open(
        Some(1),
        false,
        false,
        Starting,
        false
    ));
    assert!(may_hold_unpublished_open(
        Some(1),
        false,
        false,
        Ended,
        true
    ));
    for (generation, was_ready, busy, stage, other_lease) in [
        (Some(1), false, false, Starting, true),
        (Some(1), false, false, Other, false),
        (Some(1), true, false, Ended, false),
        (Some(1), false, true, Ended, false),
        (Some(2), false, false, Ended, false),
        (None, false, false, Ended, false),
    ] {
        assert!(!may_hold_unpublished_open(
            generation,
            was_ready,
            busy,
            stage,
            other_lease
        ));
    }
}

#[test]
fn a_deadline_ends_only_its_own_command() {
    assert!(deadline_ends_command(MARK, MARK, true, true, false));
    assert!(!deadline_ends_command(MARK, MARK, false, true, false));
    assert!(!deadline_ends_command(MARK, MARK, true, false, false));
    assert!(!deadline_ends_command(MARK, MARK, true, true, true));
    for other in other_marks() {
        assert!(!deadline_ends_command(MARK, other, true, true, false));
    }
}

#[test]
fn a_deadline_keeps_text_of_the_current_turn() {
    assert!(deadline_settles_checkpoint(2, 2, false, true));
    assert!(deadline_settles_checkpoint(1, 2, true, false));
    assert!(!deadline_settles_checkpoint(3, 2, true, true));
    assert!(!deadline_settles_checkpoint(2, 2, false, false));
}
