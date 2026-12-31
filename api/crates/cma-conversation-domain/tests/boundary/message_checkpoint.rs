use cma_conversation_domain::message_checkpoint::{
    appended_row_valid, checkpoint_advance, checkpoint_current, checkpoint_in_turn,
    checkpoint_reanchors, checkpoint_recovery, checkpoint_shape_valid, reconnection_row,
    same_conversation, same_number, CheckpointAdvance, CheckpointAnchor, CheckpointRecovery,
    CheckpointShape, ConversationPosition,
};

const HELD: CheckpointAnchor<'static> = CheckpointAnchor {
    conversation_id: "native",
    runtime_generation: 2,
    active_turn: Some(7),
    after_sequence: 9,
    empty: false,
    text_published: true,
};
const IDLE: CheckpointAnchor<'static> = CheckpointAnchor {
    active_turn: None,
    empty: true,
    text_published: false,
    ..HELD
};
const WORKING: ConversationPosition<'static> = ConversationPosition {
    conversation_id: Some("native"),
    runtime_generation: Some(2),
    active_turn: Some(7),
    last_sequence: 9,
};
const RESTING: ConversationPosition<'static> = ConversationPosition {
    active_turn: None,
    ..WORKING
};

fn at(
    position: ConversationPosition<'static>,
    last_sequence: u64,
) -> ConversationPosition<'static> {
    ConversationPosition {
        last_sequence,
        ..position
    }
}

fn elsewhere() -> [ConversationPosition<'static>; 5] {
    [
        ConversationPosition {
            conversation_id: Some("other"),
            ..WORKING
        },
        ConversationPosition {
            conversation_id: None,
            ..WORKING
        },
        ConversationPosition {
            runtime_generation: Some(3),
            ..WORKING
        },
        ConversationPosition {
            runtime_generation: None,
            ..WORKING
        },
        RESTING,
    ]
}

#[test]
fn a_checkpoint_is_restored_only_for_its_own_turn() {
    use CheckpointRecovery::{CheckRows, Restore, Stale, StartEmpty};
    assert!(same_conversation(Some("a"), Some("a")) && same_conversation(None, None));
    assert!(!same_conversation(Some("a"), Some("b")) && !same_conversation(None, Some("a")));
    assert!(
        same_number(None, None) && !same_number(Some(1), None) && !same_number(Some(1), Some(2))
    );
    assert!(checkpoint_in_turn(HELD, at(WORKING, 30)));
    assert!(checkpoint_current(HELD, WORKING) && !checkpoint_current(HELD, at(WORKING, 10)));
    assert_eq!(checkpoint_recovery(HELD, WORKING, 200), Restore);
    assert_eq!(
        checkpoint_recovery(HELD, at(WORKING, 10), 200),
        CheckRows(1)
    );
    assert_eq!(
        checkpoint_recovery(HELD, at(WORKING, 209), 200),
        CheckRows(200)
    );
    assert_eq!(checkpoint_recovery(HELD, at(WORKING, 210), 200), Stale);
    assert_eq!(checkpoint_recovery(HELD, at(WORKING, 8), 200), Stale);
    assert_eq!(checkpoint_recovery(IDLE, RESTING, 200), Restore);
    assert_eq!(checkpoint_recovery(IDLE, at(RESTING, 10), 200), StartEmpty);
    for position in elsewhere() {
        assert!(!checkpoint_in_turn(HELD, position) && !checkpoint_current(HELD, position));
        assert_eq!(checkpoint_recovery(HELD, position, 200), StartEmpty);
    }
}

#[test]
fn a_held_message_moves_only_to_a_later_row_of_its_turn() {
    assert!(checkpoint_reanchors(HELD, at(WORKING, 10)));
    assert!(!checkpoint_reanchors(HELD, WORKING) && !checkpoint_reanchors(HELD, at(WORKING, 8)));
    assert!(!checkpoint_reanchors(IDLE, at(RESTING, 10)));
    for position in elsewhere() {
        assert!(!checkpoint_reanchors(HELD, at(position, 10)));
    }
}

#[test]
fn only_connection_rows_may_follow_a_held_message() {
    assert!(reconnection_row(9, 0, true, 10, true) && reconnection_row(9, 3, true, 13, true));
    for (same_agent, sequence, publishes) in [
        (false, 10, true),
        (true, 10, false),
        (true, 9, true),
        (true, 11, true),
        (true, 0, true),
    ] {
        assert!(!reconnection_row(9, 0, same_agent, sequence, publishes));
    }
    assert!(!reconnection_row(u64::MAX, 0, true, 0, true));
}

#[test]
fn an_update_carries_a_checkpoint_only_within_its_conversation() {
    use CheckpointAdvance::{DropMessage, Follow, Keep, Reconnect};
    let renewed = ConversationPosition {
        runtime_generation: Some(3),
        last_sequence: 12,
        ..WORKING
    };
    let started = ConversationPosition {
        active_turn: Some(10),
        last_sequence: 11,
        ..RESTING
    };
    assert_eq!(checkpoint_advance(HELD, WORKING, at(WORKING, 12)), Follow);
    assert_eq!(
        checkpoint_advance(HELD, at(WORKING, 10), at(WORKING, 12)),
        Keep
    );
    assert_eq!(checkpoint_advance(IDLE, WORKING, at(WORKING, 12)), Keep);

    let reconnected = |after_sequence| Reconnect {
        runtime_generation: 3,
        after_sequence,
    };
    assert_eq!(checkpoint_advance(HELD, WORKING, renewed), reconnected(12));
    assert_eq!(
        checkpoint_advance(HELD, at(WORKING, 10), renewed),
        reconnected(9)
    );
    assert_eq!(
        checkpoint_advance(HELD, WORKING, at(renewed, 8)),
        reconnected(9)
    );
    let unpublished = CheckpointAnchor {
        text_published: false,
        ..HELD
    };
    let dropped = DropMessage { keep_output: false };
    assert_eq!(checkpoint_advance(unpublished, WORKING, renewed), dropped);
    for generation in [None, Some(0)] {
        let next = ConversationPosition {
            runtime_generation: generation,
            ..renewed
        };
        assert_eq!(checkpoint_advance(HELD, WORKING, next), dropped);
    }

    assert_eq!(checkpoint_advance(IDLE, RESTING, started), Follow);
    let ended = DropMessage { keep_output: true };
    assert_eq!(checkpoint_advance(IDLE, at(RESTING, 10), started), ended);
    assert_eq!(checkpoint_advance(IDLE, RESTING, at(started, 8)), ended);
    let unnumbered = ConversationPosition {
        active_turn: Some(0),
        ..started
    };
    assert_eq!(checkpoint_advance(IDLE, RESTING, unnumbered), ended);
    assert_eq!(checkpoint_advance(HELD, WORKING, at(RESTING, 12)), ended);

    let earlier = ConversationPosition {
        runtime_generation: Some(1),
        ..RESTING
    };
    assert_eq!(checkpoint_advance(IDLE, earlier, at(RESTING, 12)), Follow);
    let held_idle = CheckpointAnchor {
        empty: false,
        ..IDLE
    };
    assert_eq!(checkpoint_advance(held_idle, earlier, RESTING), dropped);
    let other = ConversationPosition {
        conversation_id: Some("other"),
        ..RESTING
    };
    assert_eq!(checkpoint_advance(IDLE, earlier, other), dropped);
    assert_eq!(checkpoint_advance(HELD, WORKING, other), dropped);
}

#[test]
fn a_stored_checkpoint_keeps_its_limits() {
    let shape = CheckpointShape {
        version: 1,
        update_id_valid: true,
        fingerprint_valid: true,
        conversation_id_bytes: 4096,
        runtime_generation: 1,
        active_turn: Some(1),
        message_bytes: 1024,
        text_published: true,
        message_id_bytes: Some(4096),
        working_state: false,
        appended_rows: 64,
    };
    assert!(checkpoint_shape_valid(shape, 1024, 64));
    let edits: [fn(&mut CheckpointShape); 12] = [
        |shape| shape.version = 2,
        |shape| shape.update_id_valid = false,
        |shape| shape.fingerprint_valid = false,
        |shape| shape.conversation_id_bytes = 0,
        |shape| shape.conversation_id_bytes = 4097,
        |shape| shape.runtime_generation = 0,
        |shape| shape.active_turn = Some(0),
        |shape| shape.active_turn = None,
        |shape| shape.message_bytes = 1025,
        |shape| shape.message_bytes = 0,
        |shape| shape.message_id_bytes = Some(4097),
        |shape| shape.working_state = true,
    ];
    for edit in edits {
        let mut changed = shape;
        edit(&mut changed);
        assert!(!checkpoint_shape_valid(changed, 1024, 64), "{changed:?}");
    }
    assert!(!checkpoint_shape_valid(shape, 1024, 63));
    let idle = CheckpointShape {
        active_turn: None,
        message_bytes: 0,
        text_published: false,
        message_id_bytes: None,
        ..shape
    };
    assert!(checkpoint_shape_valid(idle, 1024, 64));
    assert!(appended_row_valid(None, 1, 9) && appended_row_valid(Some(8), 9, 9));
    for (previous, sequence) in [
        (None, 0),
        (None, 10),
        (Some(7), 9),
        (Some(9), 9),
        (Some(9), 10),
    ] {
        assert!(!appended_row_valid(previous, sequence, 9));
    }
    assert!(!appended_row_valid(Some(u64::MAX), 0, 9));
}
