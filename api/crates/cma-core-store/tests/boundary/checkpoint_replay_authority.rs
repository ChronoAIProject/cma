use cma_core_store::{
    agent_log_segments::conversation::ReplayAuthority,
    checkpoint_replay_authority::{
        checkpoint_lease_record, current_lease, replay, replay_at_anchor,
        require_checkpoint_replay, rules::*,
    },
    conversation_checkpoint_storage::LEASE_FIELD,
};
use layer2_core::{
    sandbox::{
        store::{AgentMessageCheckpoint, SandboxStoreError},
        Agent, AgentStatus, AgentStopReason,
    },
    AgentId,
};
use layer3_adapter::RuntimeOutputSource;
use mongodb::bson::{self, doc, Bson, Document};

use super::{
    agent_log_conversation::{checkpoint, conversing, TURN, UPDATE},
    image_update_batch::open_timeout,
};

const OTHER_UPDATE: &str = "93111111-1111-4111-8111-111111111113";

#[test]
fn only_the_lease_of_the_same_update_is_taken() {
    assert!(record_of_update(Some(UPDATE), UPDATE));
    assert!(!record_of_update(Some(OTHER_UPDATE), UPDATE));
    assert!(!record_of_update(Some(""), UPDATE));
    assert!(!record_of_update(None, UPDATE));

    let first = doc! {"op_fence": 4_i64, "operation": "pause"};
    let now = doc! {"op_fence": 5_i64};
    let row = |record: Option<Document>| {
        let mut row = doc! {"op_lease": &now};
        if let Some(record) = record {
            row.insert(LEASE_FIELD, record);
        }
        checkpoint_lease_record(&row, UPDATE)
    };
    let taken = |lease: &Document| doc! {"update_id": UPDATE, "lease": lease};
    assert_eq!(row(Some(taken(&first))), taken(&first));
    let null = doc! {"update_id": UPDATE, "lease": Bson::Null};
    assert_eq!(row(Some(null.clone())), null);
    for other in [
        doc! {"update_id": OTHER_UPDATE, "lease": &first},
        doc! {"lease": &first},
        doc! {"update_id": UPDATE},
    ] {
        assert_eq!(row(Some(other)), taken(&now));
    }
    assert_eq!(row(None), taken(&now));
    assert_eq!(checkpoint_lease_record(&doc! {}, UPDATE), null);
}

#[test]
fn a_first_record_takes_the_lease_of_the_row() {
    assert_eq!(lease_to_record(Some(4), Some(5)), Some(4));
    assert_eq!(lease_to_record(Some(4), None), Some(4));
    assert_eq!(lease_to_record(None, Some(5)), Some(5));
    assert_eq!(lease_to_record::<u8>(None, None), None);
}

#[test]
fn a_settled_lease_has_only_its_fence() {
    let settled = |fence: Bson| current_lease(&Bson::Document(doc! {"op_fence": fence}));
    assert_eq!(settled(Bson::Int64(7)), CurrentLease::Settled(7));
    assert_eq!(settled(Bson::Int32(7)), CurrentLease::Settled(7));
    for other in [Bson::Int64(-7), Bson::Double(7.0), "7".into(), Bson::Null] {
        assert_eq!(settled(other), CurrentLease::Other);
    }
    assert_eq!(current_lease(&Bson::Null), CurrentLease::Absent);
    for other in [
        Bson::Document(doc! {"op_fence": 7_i64, "operation": "pause"}),
        Bson::Document(doc! {"fence": 7_i64}),
        Bson::Document(doc! {}),
        Bson::Int64(7),
    ] {
        assert_eq!(current_lease(&other), CurrentLease::Other);
    }
}

#[test]
fn a_repeat_needs_the_lease_of_its_first_write() {
    use CurrentLease::{Absent, Other, Settled};
    for current in [Absent, Settled(4), Other] {
        assert!(replay_lease_holds(Some(true), current, 0, true));
        assert!(!replay_lease_holds(Some(false), current, 4, false));
    }
    // A checkpoint from before leases were recorded.
    assert!(replay_lease_holds(None, Absent, 0, false));
    assert!(!replay_lease_holds(None, Absent, 4, false));
    assert!(!replay_lease_holds(None, Absent, 0, true));
    assert!(replay_lease_holds(None, Settled(4), 4, false));
    assert!(!replay_lease_holds(None, Settled(5), 4, false));
    assert!(!replay_lease_holds(None, Settled(0), 0, false));
    assert!(!replay_lease_holds(None, Other, 4, false));
}

#[test]
fn a_repeat_needs_the_same_agent() {
    let same = SameAgent {
        id: true,
        created_at: true,
        creation_key: true,
        creation_fingerprint: true,
        next_fence: true,
        status: true,
        stop_reason: true,
        conversation: true,
        generation: true,
        turn_timeout: true,
        active_turn: true,
    };
    assert!(replayed_agent_unchanged(same));
    let changes: [fn(&mut SameAgent); 11] = [
        |same| same.id = false,
        |same| same.created_at = false,
        |same| same.creation_key = false,
        |same| same.creation_fingerprint = false,
        |same| same.next_fence = false,
        |same| same.status = false,
        |same| same.stop_reason = false,
        |same| same.conversation = false,
        |same| same.generation = false,
        |same| same.turn_timeout = false,
        |same| same.active_turn = false,
    ];
    for change in changes {
        let mut changed = same;
        change(&mut changed);
        assert!(!replayed_agent_unchanged(changed), "{changed:?}");
    }
}

#[test]
fn a_failed_agent_answers_only_for_a_full_log() {
    for capacity in [false, true] {
        assert!(replayable_status(true, false, capacity));
        assert!(!replayable_status(false, false, capacity));
        assert_eq!(replayable_status(false, true, capacity), capacity);
    }
}

#[test]
fn a_repeat_stands_where_the_agent_is() {
    let open = ReplayPosition {
        stored: true,
        repaired: None,
        closes_turn: false,
        timeout_blocks: false,
        after: 4,
        last: 5,
    };
    assert!(replay_position_holds(open));
    for (stored, repaired, stands) in [
        (true, Some(false), true),
        (false, Some(true), true),
        (false, Some(false), false),
        (false, None, false),
    ] {
        let at = ReplayPosition {
            stored,
            repaired,
            ..open
        };
        assert_eq!(replay_position_holds(at), stands, "{at:?}");
    }
    let held = ReplayPosition {
        timeout_blocks: true,
        ..open
    };
    assert!(!replay_position_holds(held));
    // A closed turn is not held back, but it must end the log.
    let closed = ReplayPosition {
        closes_turn: true,
        after: 5,
        ..held
    };
    assert!(replay_position_holds(closed));
    assert!(!replay_position_holds(ReplayPosition {
        after: 4,
        ..closed
    }));
}

#[test]
fn only_the_same_content_answers_an_update() {
    let same = SameCheckpoint {
        update: true,
        fingerprint: true,
        conversation: true,
        generation: true,
        active_turn: true,
        output: true,
        outcome: true,
    };
    assert_eq!(checkpoint_answer(None), ReplayAnswer::New);
    assert_eq!(checkpoint_answer(Some(same)), ReplayAnswer::Recorded);
    let changes: [fn(&mut SameCheckpoint); 6] = [
        |same| same.fingerprint = false,
        |same| same.conversation = false,
        |same| same.generation = false,
        |same| same.active_turn = false,
        |same| same.output = false,
        |same| same.outcome = false,
    ];
    for change in changes {
        let mut changed = same;
        change(&mut changed);
        let answer = checkpoint_answer(Some(changed));
        assert_eq!(answer, ReplayAnswer::Conflict, "{changed:?}");
        changed.update = false;
        assert_eq!(checkpoint_answer(Some(changed)), ReplayAnswer::New);
    }
}

#[test]
fn a_repair_waits_for_its_position() {
    for stored in [None, Some(3), Some(4), Some(5)] {
        assert!(anchor_reached(false, stored, 4));
    }
    assert!(anchor_reached(true, Some(4), 4));
    assert!(anchor_reached(true, Some(5), 4));
    assert!(!anchor_reached(true, Some(3), 4));
    assert!(!anchor_reached(true, None, 4));
}

#[test]
fn a_stored_update_returns_its_outcome_once_more() {
    let agent = conversing(5);
    let stored = checkpoint(&agent, UPDATE);
    let outcome = Ok(Some(stored.outcome.clone()));
    assert_eq!(replay(Some(&stored), &stored), outcome);
    assert_eq!(replay(None, &stored), Ok(None));
    assert_eq!(
        replay(Some(&stored), &checkpoint(&agent, OTHER_UPDATE)),
        Ok(None)
    );
    let changes: [fn(&mut AgentMessageCheckpoint); 6] = [
        |next| next.update_fingerprint = "b".repeat(64),
        |next| next.native_conversation_id.push('x'),
        |next| next.runtime_generation += 1,
        |next| next.active_turn = None,
        |next| next.outcome.turn_closed = true,
        |next| {
            next.output = Some(RuntimeOutputSource {
                stream_id: "66666666-6666-4666-8666-666666666666".into(),
                cursor: 3,
                native_conversation_id: next.native_conversation_id.clone(),
                payload_sha256: "d".repeat(64),
            });
        },
    ];
    for change in changes {
        let mut next = stored.clone();
        change(&mut next);
        assert_eq!(
            replay(Some(&stored), &next),
            Err(SandboxStoreError::Conflict)
        );
    }
    // The position alone is no other content. Only a repair asks for it.
    let mut moved = stored.clone();
    moved.after_seq += 1;
    assert_eq!(replay_at_anchor(Some(&stored), &moved, false), outcome);
    assert_eq!(replay_at_anchor(Some(&stored), &moved, true), Ok(None));
    assert_eq!(replay_at_anchor(Some(&stored), &stored, true), outcome);
    assert_eq!(replay_at_anchor(None, &stored, true), Ok(None));
}

/// Ask for this checkpoint again. The row, the Agent and the request can be changed first.
fn repeated(
    change: impl FnOnce(&mut Agent, &mut Document, &mut AgentMessageCheckpoint),
    authority: (bool, bool),
) -> Result<(), SandboxStoreError> {
    let expected = conversing(5);
    let saved = checkpoint(&expected, UPDATE);
    let (mut actual, mut request) = (expected.clone(), saved.clone());
    let mut row = doc! {LEASE_FIELD: {"update_id": UPDATE, "lease": Bson::Null}};
    change(&mut actual, &mut row, &mut request);
    let (capacity, repair_anchor) = authority;
    require_checkpoint_replay(
        ReplayAuthority {
            expected: &expected,
            capacity,
            repair_anchor,
        },
        &actual,
        &row,
        &saved,
        &request,
    )
}

#[test]
fn a_repeated_checkpoint_needs_its_first_conditions() {
    let plain = (false, false);
    assert_eq!(repeated(|_, _, _| {}, plain), Ok(()));
    let conflict = Err(SandboxStoreError::Conflict);
    let changes: [fn(&mut Agent); 12] = [
        |agent| agent.id = AgentId("another".into()),
        |agent| agent.created_at.push('x'),
        |agent| agent.creation_key.push('x'),
        |agent| agent.creation_fingerprint.push('x'),
        |agent| agent.work.next_fence += 1,
        |agent| agent.status = AgentStatus::Paused,
        |agent| agent.requested_stop_reason = Some(AgentStopReason::Owner),
        |agent| agent.conversation.conversation_id = None,
        |agent| agent.conversation.runtime_generation = Some(5),
        |agent| agent.conversation.turn_timeout = Some(open_timeout(agent)),
        |agent| agent.conversation.active_turn = Some(TURN + 1),
        |agent| agent.conversation.last_seq += 1,
    ];
    for (place, change) in changes.into_iter().enumerate() {
        let answer = repeated(|agent, _, _| change(agent), plain);
        assert_eq!(answer, conflict, "change {place}");
    }
    // Another operation took the Agent after the first write.
    let taken = repeated(
        |_, row, _| {
            row.insert("op_lease", doc! {"op_fence": 7_i64});
        },
        plain,
    );
    assert_eq!(taken, conflict);
    // The request closes the turn at the last row, or before it.
    let close = |request: &mut AgentMessageCheckpoint| request.outcome.turn_closed = true;
    assert_eq!(repeated(|_, _, request| close(request), plain), Ok(()));
    let early = |_: &mut Agent, _: &mut Document, request: &mut AgentMessageCheckpoint| {
        close(request);
        request.after_seq -= 1;
    };
    assert_eq!(repeated(early, plain), conflict);
}

#[test]
fn a_repair_moves_only_a_held_message_forward() {
    let mut expected = conversing(6);
    let mut saved = checkpoint(&conversing(5), UPDATE);
    saved.assembly = bson::deserialize_from_document(doc! {
        "message_id": "message", "content": "held", "prompt_evidence": false,
    })
    .unwrap();
    let request = saved.reanchored(&expected).unwrap();
    let row = doc! {LEASE_FIELD: {"update_id": UPDATE, "lease": Bson::Null}};
    let ask = |expected: &Agent, repair_anchor, request: &AgentMessageCheckpoint| {
        let authority = ReplayAuthority {
            expected,
            capacity: false,
            repair_anchor,
        };
        require_checkpoint_replay(authority, expected, &row, &saved, request)
    };
    assert_eq!(ask(&expected, true, &request), Ok(()));
    let conflict = Err(SandboxStoreError::Conflict);
    assert_eq!(ask(&expected, false, &request), conflict);
    assert_eq!(ask(&expected, true, &saved), conflict);
    // The timeout of the open turn has ended it.
    let timeout = open_timeout(&expected).expire(1, 1).unwrap();
    assert!(timeout.blocks_dispatch());
    expected.conversation.turn_timeout = Some(timeout);
    assert_eq!(ask(&expected, true, &request), conflict);
}

#[test]
fn a_failed_agent_repeats_only_its_capacity_settlement() {
    let mut expected = conversing(5);
    expected.status = AgentStatus::Failed;
    let saved = checkpoint(&expected, UPDATE);
    for capacity in [false, true] {
        let authority = ReplayAuthority {
            expected: &expected,
            capacity,
            repair_anchor: false,
        };
        // This checkpoint is older than the recorded leases.
        let answer = require_checkpoint_replay(authority, &expected, &doc! {}, &saved, &saved);
        assert_eq!(answer.is_ok(), capacity);
    }
}

#[test]
fn only_the_same_checkpoint_is_read_in_segments() {
    for (segmented, same, on) in [
        (false, false, true),
        (false, true, true),
        (true, true, true),
        (true, false, false),
    ] {
        assert_eq!(checkpoint_read_on(segmented, same), on);
    }
}
