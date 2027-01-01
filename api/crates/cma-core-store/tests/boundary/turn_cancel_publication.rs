use cma_core_store::agent_commands::{
    legacy_evidence::rules::{Delivery, DeliveryState},
    turn_cancel_publication::{
        cancel_proof,
        rules::{
            entry_ends_turn, missed_stop_step, open_stop_holds, publication_closes_stop, stop_end,
            stop_is_eligible, stop_is_final, stopped_message_holds, LoggedDelivery, MissedStop,
            OpenStop, PublishedEnd, SentCommand, StopEnd,
        },
    },
};
use layer2_core::sandbox::{agent_io::CommandLedgerError, AgentLogEntry, AgentLogKind};
use mongodb::bson::doc;

use crate::turn_cancel::stop;

const CREATED: &str = "2026-09-05T00:00:00Z";
const SENT: &str = "2026-09-05T00:31:00Z";

#[test]
fn a_publication_closes_the_turn_of_its_stop() {
    let end = PublishedEnd {
        ready: true,
        in_turn: false,
        turn_before: Some(7),
        generation_before: Some(4),
        interrupt: true,
        turn: 7,
        generation: 4,
    };
    assert!(publication_closes_stop(end));
    for other in [
        PublishedEnd {
            ready: false,
            ..end
        },
        PublishedEnd {
            in_turn: true,
            ..end
        },
        PublishedEnd {
            turn_before: Some(8),
            ..end
        },
        PublishedEnd {
            turn_before: None,
            ..end
        },
        PublishedEnd {
            generation_before: Some(5),
            ..end
        },
        PublishedEnd {
            generation_before: None,
            ..end
        },
        PublishedEnd {
            interrupt: false,
            ..end
        },
    ] {
        assert!(!publication_closes_stop(other));
    }
}

#[test]
fn only_the_end_of_this_turn_is_its_cutoff() {
    assert!(entry_ends_turn(Some(7), 7));
    assert!(!entry_ends_turn(Some(8), 7));
    assert!(!entry_ends_turn(None, 7));
}

#[test]
fn a_pending_write_keeps_the_stop_open() {
    let observed = Delivery {
        operation: 9,
        kind: "interrupt",
        state: DeliveryState::ExecutionObserved,
    };
    let entry = |sequence, delivery| LoggedDelivery {
        sequence,
        delivery: Some(delivery),
    };
    let own = [
        LoggedDelivery {
            sequence: 9,
            delivery: None,
        },
        entry(10, observed),
    ];
    for written in [false, true] {
        assert!(stop_is_final(None, written, &own, 9, 11));
        assert!(!stop_is_final(None, written, &[], 9, 11));
        for other in [
            // The observation at the cutoff itself, or after it.
            entry(11, observed),
            entry(12, observed),
            entry(
                10,
                Delivery {
                    operation: 8,
                    ..observed
                },
            ),
            entry(
                10,
                Delivery {
                    kind: "steer",
                    ..observed
                },
            ),
            entry(
                10,
                Delivery {
                    state: DeliveryState::DispatchFenced,
                    ..observed
                },
            ),
            entry(
                10,
                Delivery {
                    state: DeliveryState::Other,
                    ..observed
                },
            ),
        ] {
            assert!(!stop_is_final(None, written, &[other], 9, 11), "{other:?}");
            // A completed turn asks only for the write.
            assert_eq!(stop_is_final(Some(7), written, &[other], 9, 11), written);
        }
        assert_eq!(stop_is_final(Some(7), written, &own, 9, 11), written);
    }
}

#[test]
fn a_completed_turn_keeps_its_message() {
    assert_eq!(stop_end(Some(7)), StopEnd::Missed);
    assert_eq!(stop_end(None), StopEnd::Cancelled);
}

#[test]
fn a_parked_stop_is_left_to_its_recovery() {
    for (parked, rechecked) in [(false, false), (true, false), (false, true), (true, true)] {
        assert_eq!(
            stop_is_eligible(false, false, parked, rechecked),
            !parked && !rechecked
        );
        assert!(stop_is_eligible(false, true, parked, rechecked));
        assert!(!stop_is_eligible(true, false, parked, rechecked));
        assert!(!stop_is_eligible(true, true, parked, rechecked));
    }
}

#[test]
fn only_an_unchanged_open_stop_is_settled() {
    let stop = OpenStop {
        in_progress: true,
        same_as_read: Some(true),
        person: Some("owner"),
        agent_created_at: CREATED,
        fenced_at: SENT,
        observed_at: Some(10),
    };
    let holds = |stop| open_stop_holds(stop, "owner", CREATED, SENT, 11);
    assert!(holds(stop));
    assert!(holds(OpenStop {
        same_as_read: None,
        observed_at: None,
        ..stop
    }));
    for other in [
        OpenStop {
            in_progress: false,
            ..stop
        },
        OpenStop {
            same_as_read: Some(false),
            ..stop
        },
        OpenStop {
            person: Some("other"),
            ..stop
        },
        OpenStop {
            person: None,
            ..stop
        },
        OpenStop {
            agent_created_at: SENT,
            ..stop
        },
        OpenStop {
            fenced_at: CREATED,
            ..stop
        },
        OpenStop {
            observed_at: Some(11),
            ..stop
        },
    ] {
        assert!(!holds(other));
    }
}

#[test]
fn a_stopped_message_was_sent_before_the_stop() {
    let stop = SentCommand {
        generation: 4,
        sequence: 9,
    };
    let message = SentCommand {
        generation: 4,
        sequence: 6,
    };
    let holds = |ended, completed, recovery| {
        stopped_message_holds(ended, completed, recovery, Some(message), stop)
    };
    for recovery in [false, true] {
        assert!(holds(false, false, recovery));
        // A message that failed or was cancelled is never settled again.
        assert!(!holds(true, false, recovery));
        assert_eq!(holds(true, true, recovery), recovery);
        let later = SentCommand {
            sequence: 9,
            ..message
        };
        let moved = SentCommand {
            generation: 5,
            ..message
        };
        for other in [None, Some(later), Some(moved)] {
            assert!(!stopped_message_holds(false, false, recovery, other, stop));
        }
    }
}

#[test]
fn a_recovery_holds_the_parent_first() {
    for held in [None, Some(false), Some(true)] {
        assert_eq!(missed_stop_step(false, held), MissedStop::Write);
    }
    assert_eq!(missed_stop_step(true, None), MissedStop::FenceParent);
    assert_eq!(missed_stop_step(true, Some(true)), MissedStop::Write);
    assert_eq!(missed_stop_step(true, Some(false)), MissedStop::Conflict);
}

#[test]
fn a_stop_and_its_message_share_one_proof() {
    let agent = stop().agent;
    let entry = |seq| AgentLogEntry {
        agent_id: agent.id.clone(),
        seq,
        appended_at: SENT.into(),
        kind: AgentLogKind::TurnInterrupted { turn_sequence: 7 },
    };
    assert_eq!(
        cancel_proof(("key", 2), 4, 7, &entry(11)),
        Ok(doc! {
            "op_id": "key", "op_fence": 2_i64, "event_cursor": 11_i64,
            "runtime_generation": 4_i64, "turn_sequence": 7_i64, "at": SENT,
        })
    );
    let (invalid, corrupt) = (CommandLedgerError::Invalid, CommandLedgerError::Corrupt);
    let proof = |fence, generation, turn, seq| {
        cancel_proof(("key", fence), generation, turn, &entry(seq)).map(|_| ())
    };
    assert_eq!(proof(u64::MAX, u64::MAX, 7, 11), Err(invalid.clone()));
    assert_eq!(proof(2, u64::MAX, 7, u64::MAX), Err(invalid.clone()));
    assert_eq!(proof(2, u64::MAX, u64::MAX, 11), Err(corrupt));
    assert_eq!(proof(2, 4, u64::MAX, 11), Err(invalid));
}
