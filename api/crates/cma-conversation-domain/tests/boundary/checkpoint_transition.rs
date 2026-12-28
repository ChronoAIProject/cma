use cma_conversation_domain::checkpoint::{
    finish_checkpoint_turn, CheckpointTurn, CheckpointTurnMismatch, MessageRole, TurnOutcome,
};
use MessageRole::{Agent, Owner};
use TurnOutcome::{Active, Completed, Failed, Interrupted};

fn populated() -> CheckpointTurn {
    CheckpointTurn {
        active_turn_sequence: Some(8),
        latest_message_sequence: Some(13),
        latest_message_role: Some(Agent),
        latest_message_nonempty: true,
        active_owner_message: true,
        active_agent_message_count: 3,
        active_gap_frames: 0,
        latest_outcome: Some(Active),
        answer_turn_sequence: Some(2),
        answer_sequence: Some(4),
        steering_expected_sequence: Some(17),
        turn_metadata_set: true,
        steering_fence_appended_at: Some("opaque fence".into()),
    }
}

#[test]
fn terminal_transition_preserves_refusals_and_replaces_the_whole_turn() {
    for outcome in [Completed, Failed, Interrupted, Active] {
        for (active_turn, owner_seen, sequence) in [
            (None, true, 8),
            (Some(7), true, 8),
            (Some(9), true, 8),
            (Some(8), false, 8),
            (Some(8), true, 9),
        ] {
            let mut turn = CheckpointTurn {
                active_turn_sequence: active_turn,
                active_owner_message: owner_seen,
                active_gap_frames: 1,
                ..populated()
            };
            let before = turn.clone();
            assert_eq!(
                finish_checkpoint_turn(&mut turn, sequence, outcome),
                Err(CheckpointTurnMismatch)
            );
            assert_eq!(turn, before);
        }
    }

    for (sequence, outcome, gaps, role, nonempty, latest, expected, answer) in [
        (
            8,
            Completed,
            0,
            Some(Agent),
            true,
            Some(13),
            Completed,
            Some(13),
        ),
        (8, Completed, 1, Some(Agent), true, Some(13), Failed, None),
        (
            8,
            Completed,
            u64::MAX,
            Some(Agent),
            true,
            Some(13),
            Failed,
            None,
        ),
        (
            8,
            Completed,
            0,
            Some(Owner),
            true,
            Some(13),
            Completed,
            None,
        ),
        (8, Completed, 0, None, true, Some(13), Completed, None),
        (
            8,
            Completed,
            0,
            Some(Agent),
            false,
            Some(13),
            Completed,
            None,
        ),
        (8, Completed, 0, Some(Agent), true, None, Completed, Some(0)),
        (
            0,
            Completed,
            0,
            Some(Agent),
            true,
            Some(u64::MAX),
            Completed,
            Some(u64::MAX),
        ),
        (
            u64::MAX,
            Completed,
            0,
            Some(Agent),
            true,
            Some(0),
            Completed,
            Some(0),
        ),
        (8, Failed, 0, Some(Agent), true, Some(13), Failed, None),
        (8, Failed, 1, Some(Agent), true, Some(13), Failed, None),
        (
            8,
            Interrupted,
            0,
            Some(Agent),
            true,
            Some(13),
            Interrupted,
            None,
        ),
        (
            8,
            Interrupted,
            1,
            Some(Agent),
            true,
            Some(13),
            Interrupted,
            None,
        ),
        (8, Active, 0, Some(Agent), true, Some(13), Active, None),
    ] {
        let mut turn = CheckpointTurn {
            active_turn_sequence: Some(sequence),
            active_gap_frames: gaps,
            latest_message_role: role,
            latest_message_nonempty: nonempty,
            latest_message_sequence: latest,
            ..populated()
        };
        assert_eq!(finish_checkpoint_turn(&mut turn, sequence, outcome), Ok(()));
        assert_eq!(
            turn,
            CheckpointTurn {
                active_turn_sequence: None,
                latest_message_sequence: None,
                latest_message_role: None,
                latest_message_nonempty: false,
                active_owner_message: false,
                active_agent_message_count: 0,
                active_gap_frames: 0,
                latest_outcome: Some(expected),
                answer_turn_sequence: answer.map(|_| sequence),
                answer_sequence: answer,
                steering_expected_sequence: None,
                turn_metadata_set: false,
                steering_fence_appended_at: None,
            }
        );
        let finished = turn.clone();
        assert_eq!(
            finish_checkpoint_turn(&mut turn, sequence, outcome),
            Err(CheckpointTurnMismatch)
        );
        assert_eq!(turn, finished);
    }
}

#[test]
fn checkpoint_turn_types_keep_their_public_contract() {
    use serde::de::value::{Error, StrDeserializer, U32Deserializer};
    use serde::Deserialize;

    fn copy<T: Copy + Eq>(value: T) -> T {
        value
    }
    fn cloned<T: Clone + Eq>(value: &T) -> T {
        value.clone()
    }

    for (index, role, label, debug) in [(0, Owner, "owner", "Owner"), (1, Agent, "agent", "Agent")]
    {
        assert_eq!(copy(role), cloned(&role));
        assert_eq!(format!("{role:?}"), debug);
        assert_eq!(
            MessageRole::deserialize(StrDeserializer::<Error>::new(label)).unwrap(),
            role
        );
        assert_eq!(
            MessageRole::deserialize(U32Deserializer::<Error>::new(index)).unwrap(),
            role
        );
        for invalid in [debug, " owner", "agent ", "unknown"] {
            assert!(MessageRole::deserialize(StrDeserializer::<Error>::new(invalid)).is_err());
        }
    }
    assert_ne!(Owner, Agent);
    assert!(MessageRole::deserialize(U32Deserializer::<Error>::new(2)).is_err());

    let outcomes = [
        (0, Completed, "completed", "Completed"),
        (1, Failed, "failed", "Failed"),
        (2, Interrupted, "interrupted", "Interrupted"),
        (3, Active, "active", "Active"),
    ];
    for (index, outcome, label, debug) in outcomes {
        assert_eq!(copy(outcome), cloned(&outcome));
        assert_eq!(format!("{outcome:?}"), debug);
        assert_eq!(
            TurnOutcome::deserialize(StrDeserializer::<Error>::new(label)).unwrap(),
            outcome
        );
        assert_eq!(
            TurnOutcome::deserialize(U32Deserializer::<Error>::new(index)).unwrap(),
            outcome
        );
        for (other, candidate, _, _) in outcomes {
            assert_eq!(outcome == candidate, index == other);
        }
        for invalid in [debug, " failed", "completed ", "unknown"] {
            assert!(TurnOutcome::deserialize(StrDeserializer::<Error>::new(invalid)).is_err());
        }
    }
    assert!(TurnOutcome::deserialize(U32Deserializer::<Error>::new(4)).is_err());
    assert_eq!(
        copy(CheckpointTurnMismatch),
        cloned(&CheckpointTurnMismatch)
    );
    assert_eq!(
        format!("{CheckpointTurnMismatch:?}"),
        "CheckpointTurnMismatch"
    );
    let turn = populated();
    assert_eq!(cloned(&turn), populated());
    for different in [
        CheckpointTurn {
            active_turn_sequence: Some(9),
            ..populated()
        },
        CheckpointTurn {
            latest_message_sequence: Some(14),
            ..populated()
        },
        CheckpointTurn {
            latest_message_role: Some(Owner),
            ..populated()
        },
        CheckpointTurn {
            latest_message_nonempty: false,
            ..populated()
        },
        CheckpointTurn {
            active_owner_message: false,
            ..populated()
        },
        CheckpointTurn {
            active_agent_message_count: 4,
            ..populated()
        },
        CheckpointTurn {
            active_gap_frames: 1,
            ..populated()
        },
        CheckpointTurn {
            latest_outcome: Some(Interrupted),
            ..populated()
        },
        CheckpointTurn {
            answer_turn_sequence: Some(3),
            ..populated()
        },
        CheckpointTurn {
            answer_sequence: Some(5),
            ..populated()
        },
        CheckpointTurn {
            steering_expected_sequence: Some(18),
            ..populated()
        },
        CheckpointTurn {
            turn_metadata_set: false,
            ..populated()
        },
        CheckpointTurn {
            steering_fence_appended_at: Some("other".into()),
            ..populated()
        },
    ] {
        assert_ne!(turn, different);
        assert_eq!(cloned(&different), different);
    }
    assert_eq!(
        format!("{turn:?}"),
        concat!(
            "CheckpointTurn { active_turn_sequence: Some(8), latest_message_sequence: Some(13), ",
            "latest_message_role: Some(Agent), latest_message_nonempty: true, ",
            "active_owner_message: true, active_agent_message_count: 3, active_gap_frames: 0, ",
            "latest_outcome: Some(Active), answer_turn_sequence: Some(2), ",
            "answer_sequence: Some(4), ",
            "steering_expected_sequence: Some(17), turn_metadata_set: true, ",
            "steering_fence_appended_at: Some(\"opaque fence\") }"
        )
    );
}
