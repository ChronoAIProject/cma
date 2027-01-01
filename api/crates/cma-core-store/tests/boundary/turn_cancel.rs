use cma_core_store::agent_commands::{
    records,
    turn_cancel::{
        binding, matches_requested_stop, read_turn_cancel,
        rules::{
            cancel_presence, cancel_receipt_holds, outcome_presence, response_state,
            stop_outcome_holds, stop_was_requested, target_state, AgentOperation, CancelPresence,
            CancelReceipt, CompletedStop, CurrentTarget, OutcomePresence, ResponseState,
            StopCommand, StopOutcome, StopTarget, StoredStop, TargetState,
        },
        validate_retained_cancel,
    },
};
use layer2_core::{
    ids::AgentCommandId,
    operation_keys::DeterministicKeyTree,
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, AgentCommand, AgentResponseStatus, CommandClaim, CommandDispatch,
            CommandLedgerError, ControlRevisionPolicy, TargetedControlReservation,
            TargetedResponse,
        },
        Agent, AgentOperationDelivery, AgentOperationIntent, AgentOperationRecord, AgentStatus,
    },
    SubjectId,
};
use mongodb::bson::{doc, serialize_to_bson, Bson, Document};

use crate::{queued_interrupt::command, retained_decisions};

const SENT_AT: &str = "2026-09-05T00:31:00Z";

/// A running message and the Stop that was sent to its turn.
pub(super) struct Stop {
    pub agent: Agent,
    pub message: AdmittedAgentCommand,
    pub control: AdmittedAgentCommand,
    pub row: Document,
}

fn sent(command: &mut AdmittedAgentCommand, sequence: u64) {
    let envelope = &command.receipt.envelope;
    command.status = AgentResponseStatus::InProgress;
    command.work.dispatch = Some(CommandDispatch {
        claim: CommandClaim {
            agent_id: envelope.agent_id.clone(),
            command_id: envelope.command_id.clone(),
            holder: "worker".into(),
            fence: 2,
        },
        operation_sequence: sequence,
        turn_sequence: 7,
        runtime_generation: 4,
        fenced_at: SENT_AT.into(),
        delivery: AgentOperationDelivery::DispatchFenced,
    });
}

pub(super) fn stop() -> Stop {
    let mut agent = retained_decisions::agent();
    agent.status = AgentStatus::Working;
    agent.conversation.active_turn = Some(7);
    agent.conversation.last_seq = 10;
    agent.conversation.operation = Some(AgentOperationRecord {
        sequence: 9,
        runtime_generation: 4,
        turn_sequence: 7,
        intent: AgentOperationIntent::Interrupt,
        state: AgentOperationDelivery::WriteConfirmed,
        dispatch_fenced_at: SENT_AT.into(),
        write_confirmed_at: Some(SENT_AT.into()),
        execution_observed_at: None,
        failed_at: None,
        failure: None,
    });
    let mut message = command(AgentCommand::message("work"))
        .record(1, 5, None)
        .unwrap();
    sent(&mut message, 6);
    let interrupt = command(AgentCommand::Interrupt);
    let mut control = interrupt.record(2, 8, Some(7)).unwrap();
    sent(&mut control, 9);
    let target = TargetedControlReservation {
        command: interrupt,
        target: TargetedResponse {
            response_id: message.receipt.response_id.clone().unwrap(),
            turn_sequence: 7,
        },
        observed_agent_revision: agent.revision,
        revision_policy: ControlRevisionPolicy::PublicCancel,
        agent_created_at: agent.created_at.clone(),
        retry_deadline: None,
    };
    let id = control.receipt.envelope.command_id.clone();
    let binding = target.binding_for(&id, &message).unwrap();
    let key = DeterministicKeyTree::new(agent.id.as_str(), id.as_str(), 3)
        .supervisor_operation_key("cancel_turn");
    let mut row = records::document(&control).unwrap();
    row.insert("explicit_control", serialize_to_bson(&binding).unwrap());
    row.insert(
        "turn_cancel",
        doc! {
            "op_key": key.as_str(), "fence": 3_i64, "turn_sequence": 7_i64,
            "runtime_generation": 4_i64, "deadline": &control.queue_deadline,
        },
    );
    Stop {
        agent,
        message,
        control,
        row,
    }
}

fn with(row: &Document, path: (&str, &str), value: impl Into<Bson>) -> Document {
    let mut changed = row.clone();
    changed
        .get_document_mut(path.0)
        .unwrap()
        .insert(path.1, value);
    changed
}

/// The same Stop after its turn was interrupted at entry 11.
fn completed() -> Stop {
    let mut stop = stop();
    stop.control.status = AgentResponseStatus::Completed;
    let key = stop.row.get_document("turn_cancel").unwrap();
    let outcome = doc! {
        "op_id": key.get_str("op_key").unwrap(), "op_fence": 2_i64, "event_cursor": 11_i64,
        "turn_sequence": 7_i64, "runtime_generation": 4_i64, "at": SENT_AT,
    };
    stop.row.insert("turn_cancel_outcome", outcome);
    stop
}

#[test]
fn an_outcome_without_a_receipt_is_corrupt() {
    assert_eq!(cancel_presence(true, true, true), CancelPresence::Read);
    assert_eq!(
        cancel_presence(false, false, false),
        CancelPresence::Without
    );
    assert_eq!(cancel_presence(false, true, false), CancelPresence::Corrupt);
    assert_eq!(cancel_presence(false, false, true), CancelPresence::Corrupt);

    let Stop {
        control, mut row, ..
    } = stop();
    row.remove("turn_cancel");
    assert!(read_turn_cancel(&row, &control).unwrap().is_none());
    assert!(binding(&row).unwrap().is_some());
    row.insert("turn_cancel_outcome", doc! {});
    assert_eq!(
        read_turn_cancel(&row, &control).map(|_| ()),
        Err(CommandLedgerError::Corrupt)
    );
}

#[test]
fn a_receipt_names_its_own_command() {
    let command = StopCommand {
        interrupt: true,
        op_key: "key",
        deadline: "deadline",
        turn: 7,
        dispatched_generation: Some(4),
    };
    let receipt = CancelReceipt {
        op_key: Some("key"),
        deadline: Some("deadline"),
        fence: 3,
        turn: 7,
        generation: 4,
    };
    assert!(cancel_receipt_holds(receipt, command));
    let unsent = StopCommand {
        dispatched_generation: None,
        ..command
    };
    assert!(cancel_receipt_holds(receipt, unsent));
    let unnumbered = CancelReceipt {
        generation: 0,
        ..receipt
    };
    assert!(!cancel_receipt_holds(unnumbered, unsent));
    let message = StopCommand {
        interrupt: false,
        ..command
    };
    assert!(!cancel_receipt_holds(receipt, message));

    let Stop { control, row, .. } = stop();
    let (binding, authority) = read_turn_cancel(&row, &control).unwrap().unwrap();
    assert_eq!(binding.turn_sequence, 7);
    assert_eq!(authority.runtime_generation, 4);
    let key = row.get_document("turn_cancel").unwrap();
    assert_eq!(authority.operation_key, key.get_str("op_key").unwrap());
    for damaged in [
        with(&row, ("turn_cancel", "op_key"), "another"),
        with(&row, ("turn_cancel", "op_key"), Bson::Null),
        with(&row, ("turn_cancel", "deadline"), SENT_AT),
        // The operation key was derived from fence 3.
        with(&row, ("turn_cancel", "fence"), 4_i64),
        with(&row, ("turn_cancel", "fence"), 0_i64),
        with(&row, ("turn_cancel", "fence"), -3_i64),
        with(&row, ("turn_cancel", "turn_sequence"), 8_i64),
        with(&row, ("turn_cancel", "runtime_generation"), 5_i64),
        with(&row, ("turn_cancel", "runtime_generation"), 4_i32),
    ] {
        assert_eq!(
            read_turn_cancel(&damaged, &control).map(|_| ()),
            Err(CommandLedgerError::Corrupt)
        );
    }
    let mut targetless = row.clone();
    targetless.remove("explicit_control");
    assert_eq!(
        read_turn_cancel(&targetless, &control).map(|_| ()),
        Err(CommandLedgerError::Corrupt)
    );
}

#[test]
fn only_a_completed_stop_holds_an_outcome() {
    for stored in [false, true] {
        assert_eq!(outcome_presence(true, stored, true), OutcomePresence::Read);
        assert_eq!(
            outcome_presence(true, stored, false),
            OutcomePresence::Missing
        );
    }
    for readable in [false, true] {
        assert_eq!(
            outcome_presence(false, true, readable),
            OutcomePresence::Unexpected
        );
        assert_eq!(
            outcome_presence(false, false, readable),
            OutcomePresence::Without
        );
    }

    let corrupt = Err(CommandLedgerError::Corrupt);
    let (open, mut done) = (stop(), completed());
    assert_eq!(validate_retained_cancel(&open.row, &open.control), Ok(()));
    assert_eq!(validate_retained_cancel(&done.row, &done.control), Ok(()));
    // The same outcome on a Stop that is still in progress.
    assert_eq!(validate_retained_cancel(&done.row, &open.control), corrupt);
    assert_eq!(validate_retained_cancel(&open.row, &done.control), corrupt);
    done.row.insert("turn_cancel_outcome", "unreadable");
    assert_eq!(validate_retained_cancel(&done.row, &done.control), corrupt);
}

#[test]
fn an_outcome_follows_everything_the_stop_has_seen() {
    let stop = CompletedStop {
        op_key: "key",
        turn: 7,
        generation: 4,
        received_at: 8,
        dispatched_at: Some(9),
        observed_at: Some(10),
    };
    let outcome = StopOutcome {
        op_key: Some("key"),
        fence: 2,
        cutoff: 11,
        turn: 7,
        generation: 4,
        readable_time: true,
    };
    assert!(stop_outcome_holds(outcome, stop));
    // Each of the three places is the last one that the Stop has seen once.
    for (received_at, dispatched_at, observed_at) in [
        (11, None, None),
        (8, Some(11), None),
        (8, Some(9), Some(11)),
    ] {
        let later = CompletedStop {
            received_at,
            dispatched_at,
            observed_at,
            ..stop
        };
        assert!(!stop_outcome_holds(outcome, later));
        let after = StopOutcome {
            cutoff: 12,
            ..outcome
        };
        assert!(stop_outcome_holds(after, later));
    }

    let done = completed();
    for (field, value) in [
        ("op_id", Bson::from("another")),
        ("op_fence", Bson::from(0_i64)),
        ("event_cursor", Bson::from(9_i64)),
        ("turn_sequence", Bson::from(8_i64)),
        ("runtime_generation", Bson::from(5_i64)),
        ("at", Bson::from("yesterday")),
        ("event_cursor", Bson::Null),
    ] {
        let damaged = with(&done.row, ("turn_cancel_outcome", field), value);
        assert_eq!(
            validate_retained_cancel(&damaged, &done.control),
            Err(CommandLedgerError::Corrupt),
            "{field}"
        );
    }
}

#[test]
fn only_the_confirmed_open_stop_requested_the_end() {
    let Stop {
        agent,
        message,
        control,
        row,
    } = stop();
    let id = &control.receipt.envelope.command_id;
    assert!(matches_requested_stop(&row, &agent, &message, id));
    assert!(!matches_requested_stop(
        &row,
        &agent,
        &message,
        &AgentCommandId::generate()
    ));
    type Change = fn(&mut Agent);
    let changes: [Change; 9] = [
        |agent| agent.created_at = SENT_AT.into(),
        |agent| agent.owner = SubjectId("another".into()),
        |agent| agent.conversation.operation = None,
        |agent| operation(agent).intent = AgentOperationIntent::steer("work"),
        |agent| operation(agent).state = AgentOperationDelivery::ExecutionObserved,
        |agent| operation(agent).sequence = 10,
        |agent| operation(agent).dispatch_fenced_at = "2026-09-05T00:31:01Z".into(),
        |agent| operation(agent).turn_sequence = 8,
        |agent| operation(agent).runtime_generation = 5,
    ];
    for (index, change) in changes.into_iter().enumerate() {
        let mut agent = agent.clone();
        change(&mut agent);
        assert!(
            !matches_requested_stop(&row, &agent, &message, id),
            "{index}"
        );
    }
    let mut other = command(AgentCommand::message("other"))
        .record(1, 5, None)
        .unwrap();
    sent(&mut other, 6);
    assert!(!matches_requested_stop(&row, &agent, &other, id));
    let mut settled = row.clone();
    settled.insert("turn_cancel_outcome", doc! {});
    assert!(!matches_requested_stop(&settled, &agent, &message, id));
    let mut targetless = row.clone();
    targetless.remove("turn_cancel");
    assert!(!matches_requested_stop(&targetless, &agent, &message, id));

    // The three marks and the second generation have no place in these rows.
    let stored = StoredStop {
        command_id: "stop",
        agent_created_at: SENT_AT,
        in_progress: true,
        own_response: true,
        person: Some("owner"),
        settled: false,
        parked: false,
        rechecked: false,
        sequence: 9,
        fenced_at: SENT_AT,
        turn: 7,
        generation: 4,
        receipt_generation: 4,
    };
    let last = AgentOperation {
        requested_id: "stop",
        agent_owner: "owner",
        agent_created_at: SENT_AT,
        interrupt: true,
        confirmed: true,
        sequence: 9,
        fenced_at: SENT_AT,
        turn: 7,
        generation: 4,
    };
    assert!(stop_was_requested(stored, last));
    for changed in [
        StoredStop {
            in_progress: false,
            ..stored
        },
        StoredStop {
            parked: true,
            ..stored
        },
        StoredStop {
            rechecked: true,
            ..stored
        },
        StoredStop {
            receipt_generation: 5,
            ..stored
        },
        // Another person, and an organization, for the otherwise identical Stop.
        StoredStop {
            person: Some("other"),
            ..stored
        },
        StoredStop {
            person: None,
            ..stored
        },
    ] {
        assert!(!stop_was_requested(changed, last));
    }
}

fn operation(agent: &mut Agent) -> &mut AgentOperationRecord {
    agent.conversation.operation.as_mut().unwrap()
}

#[test]
fn a_replaced_runtime_is_reported_before_a_changed_turn() {
    let target = StopTarget {
        agent_created_at: SENT_AT,
        generation: 4,
        turn: 7,
    };
    let current = CurrentTarget {
        agent_created_at: SENT_AT,
        live: true,
        generation: Some(4),
        turn: Some(7),
    };
    assert_eq!(target_state(target, current), TargetState::Held);
    for turn in [None, Some(8)] {
        let moved = CurrentTarget { turn, ..current };
        assert_eq!(target_state(target, moved), TargetState::TurnChanged);
        for replaced in [
            CurrentTarget {
                agent_created_at: "2026-09-05T00:31:01Z",
                ..moved
            },
            CurrentTarget {
                live: false,
                ..moved
            },
            CurrentTarget {
                generation: Some(5),
                ..moved
            },
            CurrentTarget {
                generation: None,
                ..moved
            },
        ] {
            assert_eq!(target_state(target, replaced), TargetState::RuntimeReplaced);
        }
    }
}

#[test]
fn a_held_target_is_lost_with_its_response() {
    assert_eq!(response_state(Some(4), 4, false), ResponseState::Running);
    assert_eq!(response_state(Some(4), 4, true), ResponseState::Settled);
    for ended in [false, true] {
        assert_eq!(response_state(Some(5), 4, ended), ResponseState::Corrupt);
        assert_eq!(response_state(None, 4, ended), ResponseState::Corrupt);
    }
}
