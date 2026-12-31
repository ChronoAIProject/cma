use cma_conversation_domain::checkpoint::TurnOutcome;
use cma_conversation_domain::checkpoint_log::{
    accept_checkpoint_row, answers_checkpoint_turn, awaits_owner_input, checkpoint_fence,
    checkpoint_owner_step, matches_checkpoint_agent, valid_checkpoint_state, valid_log_positions,
    valid_queued_rows, CheckpointFenceRefusal, CheckpointHead, CheckpointOwnerStep,
    CheckpointRowRefusal, CheckpointState,
};

const EMPTY: CheckpointState = CheckpointState {
    created: true,
    latest_turn: None,
    active: None,
    outcome: None,
    message: None,
    message_role: false,
    message_text: false,
    owner: false,
    answers: 0,
    lost_frames: 0,
    metadata: false,
    fenced: false,
    fence_dated: None,
    answer_turn: None,
    answer: None,
};
const RUNNING: CheckpointState = CheckpointState {
    latest_turn: Some(4),
    active: Some(4),
    outcome: Some(TurnOutcome::Active),
    ..EMPTY
};
const DONE: CheckpointState = CheckpointState {
    latest_turn: Some(4),
    outcome: Some(TurnOutcome::Completed),
    answer_turn: Some(4),
    answer: Some(6),
    ..EMPTY
};

#[test]
fn a_fence_waits_for_the_next_dated_row() {
    assert_eq!(accept_checkpoint_row(true, None, 4), Ok(()));
    assert_eq!(accept_checkpoint_row(true, Some(4), 4), Ok(()));
    for expected in [3, 5] {
        assert_eq!(
            accept_checkpoint_row(true, Some(expected), 4),
            Err(CheckpointRowRefusal::FenceWithoutMessage)
        );
        assert_eq!(
            accept_checkpoint_row(false, Some(expected), 4),
            Err(CheckpointRowRefusal::Undated)
        );
    }
    assert_eq!(checkpoint_fence(4, 4, true), Ok(5));
    for (operation, sequence, owner) in [(3, 4, true), (5, 4, true), (4, 4, false)] {
        assert_eq!(
            checkpoint_fence(operation, sequence, owner),
            Err(CheckpointFenceRefusal::Misplaced)
        );
    }
    assert_eq!(
        checkpoint_fence(u64::MAX, u64::MAX, true),
        Err(CheckpointFenceRefusal::NoNextRow)
    );
}

#[test]
fn owner_messages_queue_open_or_steer() {
    for bits in 0..16u8 {
        let [steering, queued, owner, answered] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        let idle = checkpoint_owner_step(false, steering, queued, owner, answered);
        assert_eq!(idle == CheckpointOwnerStep::DuplicateQueued, queued);
        assert_eq!(idle == CheckpointOwnerStep::Queue, !queued);
        let expected = match (steering, owner, answered) {
            (true, _, _) => CheckpointOwnerStep::Steer,
            (false, false, false) => CheckpointOwnerStep::Open,
            _ => CheckpointOwnerStep::Unexpected,
        };
        assert_eq!(
            checkpoint_owner_step(true, steering, queued, owner, answered),
            expected
        );
    }
}

#[test]
fn an_agent_message_answers_owner_input() {
    assert!(answers_checkpoint_turn(true, true, false));
    assert!(!answers_checkpoint_turn(false, true, false));
    assert!(!answers_checkpoint_turn(true, false, false));
    assert!(!answers_checkpoint_turn(true, true, true));
}

#[test]
fn held_positions_name_rows_of_the_log() {
    assert!(valid_log_positions(0, &[]));
    assert!(valid_log_positions(0, &[None, None]));
    assert!(valid_log_positions(4, &[None, Some(1), Some(4), Some(4)]));
    assert!(!valid_log_positions(4, &[None, Some(1), Some(5)]));
    assert!(!valid_log_positions(4, &[Some(0), Some(1)]));
    assert!(!valid_log_positions(0, &[Some(1)]));
}

#[test]
fn only_an_open_turn_leaves_its_facts() {
    let steered = CheckpointState {
        message: Some(6),
        message_role: true,
        message_text: true,
        owner: true,
        answers: 1,
        lost_frames: 2,
        metadata: true,
        fenced: true,
        fence_dated: Some(true),
        ..RUNNING
    };
    let failed = CheckpointState {
        latest_turn: Some(4),
        outcome: Some(TurnOutcome::Failed),
        ..EMPTY
    };
    for state in [EMPTY, RUNNING, steered, DONE, failed] {
        assert!(valid_checkpoint_state(state), "{state:?}");
        assert!(!valid_checkpoint_state(CheckpointState {
            created: false,
            ..state
        }));
        assert!(!valid_checkpoint_state(CheckpointState {
            message_role: !state.message_role,
            ..state
        }));
        assert!(!valid_checkpoint_state(CheckpointState {
            fenced: !state.fenced,
            ..state
        }));
        assert!(!valid_checkpoint_state(CheckpointState {
            fence_dated: Some(false),
            fenced: true,
            ..state
        }));
        assert!(!valid_checkpoint_state(CheckpointState {
            answers: 1,
            owner: false,
            ..state
        }));
    }
    for state in [
        CheckpointState {
            latest_turn: Some(5),
            ..RUNNING
        },
        CheckpointState {
            answer_turn: Some(4),
            answer: Some(6),
            ..RUNNING
        },
        CheckpointState {
            outcome: Some(TurnOutcome::Completed),
            ..RUNNING
        },
        CheckpointState {
            active: None,
            ..RUNNING
        },
    ] {
        assert!(!valid_checkpoint_state(state), "{state:?}");
    }
    for state in [
        CheckpointState {
            owner: true,
            ..DONE
        },
        CheckpointState {
            lost_frames: 1,
            ..DONE
        },
        CheckpointState {
            metadata: true,
            ..DONE
        },
        CheckpointState {
            message: Some(6),
            message_role: true,
            ..DONE
        },
        CheckpointState {
            message_text: true,
            ..DONE
        },
        CheckpointState {
            fenced: true,
            fence_dated: Some(true),
            ..DONE
        },
        CheckpointState {
            answer: Some(4),
            ..DONE
        },
        CheckpointState {
            answer: Some(i64::MAX as u64 + 1),
            ..DONE
        },
        CheckpointState {
            answer: None,
            ..DONE
        },
        CheckpointState {
            answer_turn: None,
            ..DONE
        },
        CheckpointState {
            answer_turn: Some(3),
            ..DONE
        },
        CheckpointState {
            latest_turn: Some(0),
            answer_turn: Some(0),
            ..DONE
        },
        CheckpointState {
            outcome: Some(TurnOutcome::Interrupted),
            ..DONE
        },
    ] {
        assert!(!valid_checkpoint_state(state), "{state:?}");
    }
}

#[test]
fn queued_messages_have_distinct_rows() {
    assert!(valid_queued_rows(0, &[]));
    assert!(valid_queued_rows(4, &[4, 1, 2]));
    assert!(!valid_queued_rows(4, &[4, 1, 4]));
    assert!(!valid_queued_rows(4, &[1, 5]));
    assert!(!valid_queued_rows(4, &[1, 0]));
}

#[test]
fn a_checkpoint_describes_one_state_of_its_agent() {
    let held = CheckpointHead {
        through: 6,
        active: Some(4),
        generation: Some(2),
    };
    for (expected, waiting) in [(None, true), (Some(7), true), (Some(6), false)] {
        assert_eq!(
            matches_checkpoint_agent(held, held, true, expected),
            waiting
        );
        assert!(!matches_checkpoint_agent(held, held, false, expected));
        for agent in [
            CheckpointHead { through: 7, ..held },
            CheckpointHead {
                active: None,
                ..held
            },
            CheckpointHead {
                generation: Some(3),
                ..held
            },
        ] {
            assert!(!matches_checkpoint_agent(held, agent, true, expected));
        }
    }
}

#[test]
fn unfinished_logs_wait_for_owner_input() {
    assert!(awaits_owner_input(true, false, false));
    assert!(awaits_owner_input(true, true, true));
    assert!(awaits_owner_input(false, false, true));
    assert!(!awaits_owner_input(true, true, false));
    assert!(!awaits_owner_input(false, false, false));
}
