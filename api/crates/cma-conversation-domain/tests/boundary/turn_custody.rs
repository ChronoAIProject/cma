use cma_conversation_domain::turn_custody::{
    blocks_stale_turn, is_unconfirmed_message, stops_turn, TurnOperation,
};

const MESSAGE: TurnOperation = TurnOperation {
    sequence: 6,
    turn: 7,
    generation: 2,
};
const LATER: TurnOperation = TurnOperation {
    sequence: 9,
    ..MESSAGE
};

#[test]
fn only_the_message_or_a_settled_control_keeps_a_stale_turn_open() {
    for settled in [false, true] {
        assert!(!blocks_stale_turn(MESSAGE, MESSAGE, true, settled));
        assert!(blocks_stale_turn(MESSAGE, MESSAGE, false, settled));
    }
    assert!(!blocks_stale_turn(LATER, MESSAGE, false, true));
    assert!(blocks_stale_turn(LATER, MESSAGE, false, false));
    assert!(blocks_stale_turn(MESSAGE, LATER, true, true));
    for operation in [
        TurnOperation { turn: 8, ..LATER },
        TurnOperation {
            generation: 3,
            ..LATER
        },
    ] {
        assert!(blocks_stale_turn(operation, MESSAGE, true, true));
    }
}

#[test]
fn only_the_exact_message_is_unconfirmed() {
    assert!(is_unconfirmed_message(MESSAGE, MESSAGE, true));
    assert!(!is_unconfirmed_message(MESSAGE, MESSAGE, false));
    for operation in [
        LATER,
        TurnOperation { turn: 8, ..MESSAGE },
        TurnOperation {
            generation: 3,
            ..MESSAGE
        },
    ] {
        assert!(!is_unconfirmed_message(operation, MESSAGE, true));
    }
}

#[test]
fn a_stop_follows_the_message_of_its_turn() {
    assert!(stops_turn(LATER, MESSAGE, true));
    assert!(!stops_turn(LATER, MESSAGE, false));
    assert!(!stops_turn(MESSAGE, MESSAGE, true));
    assert!(!stops_turn(MESSAGE, LATER, true));
    assert!(!stops_turn(
        TurnOperation { turn: 8, ..LATER },
        MESSAGE,
        true
    ));
    assert!(!stops_turn(
        TurnOperation {
            generation: 3,
            ..LATER
        },
        MESSAGE,
        true
    ));
}
