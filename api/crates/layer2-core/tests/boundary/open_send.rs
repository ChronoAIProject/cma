use layer2_core::sandbox::store::open_send_rules::{
    asks_now, asks_runtime, awaits_proof, joined_state, keeps_prompt, seal_settles, send_end,
    settled_end, turn_check, AgentOperationDelivery, CommandSend, OperationSend, RuntimeProof,
    SealCheck, SealedOutputCheck, SendEnd, SendState, TurnCheck,
};

use AgentOperationDelivery::{
    DispatchFenced, ExecutionObserved, PreWriteFailed, RecoveryRequired, RuntimeLost,
    WriteConfirmed,
};

const STATES: [SendState; 4] = [
    SendState::Fenced,
    SendState::Unclear,
    SendState::Received,
    SendState::Closed,
];

#[test]
fn only_the_runtimes_proof_ends_an_unconfirmed_send() {
    for state in STATES {
        assert_eq!(send_end(state, RuntimeProof::Missing), SendEnd::Open);
    }
    for (state, unwritten, stopped) in [
        (SendState::Fenced, SendEnd::NotReceived, SendEnd::Stopped),
        (SendState::Unclear, SendEnd::NotReceived, SendEnd::Stopped),
        (SendState::Received, SendEnd::Open, SendEnd::Stopped),
        (SendState::Closed, SendEnd::Open, SendEnd::Open),
    ] {
        assert_eq!(send_end(state, RuntimeProof::NeverReceived), unwritten);
        assert_eq!(send_end(state, RuntimeProof::Stopped), stopped);
    }
}

#[test]
fn a_confirmed_or_closed_send_waits_for_no_proof() {
    assert_eq!(STATES.map(awaits_proof), [true, true, false, false]);
}

#[test]
fn an_open_send_is_asked_about_without_the_right_to_stop() {
    for state in STATES {
        let quiet = if matches!(state, SendState::Fenced | SendState::Unclear) {
            TurnCheck::Ask
        } else {
            TurnCheck::Observe
        };
        assert_eq!(turn_check(true, false, false, state), quiet);
        for (automatic, requested) in [(true, false), (false, true), (true, true)] {
            assert_eq!(
                turn_check(true, automatic, requested, state),
                TurnCheck::Stop
            );
            assert_eq!(
                turn_check(false, automatic, requested, state),
                TurnCheck::Observe
            );
        }
        assert_eq!(turn_check(false, false, false, state), TurnCheck::Observe);
    }
}

const DELIVERIES: [(AgentOperationDelivery, SendState); 6] = [
    (DispatchFenced, SendState::Fenced),
    (WriteConfirmed, SendState::Received),
    (ExecutionObserved, SendState::Received),
    (PreWriteFailed, SendState::Closed),
    (RecoveryRequired, SendState::Unclear),
    (RuntimeLost, SendState::Closed),
];

fn command(observed: Option<AgentOperationDelivery>) -> CommandSend {
    CommandSend {
        sequence: 7,
        turn: 8,
        generation: 2,
        dispatched: DispatchFenced,
        observed,
    }
}

fn operation(delivery: AgentOperationDelivery) -> OperationSend<'static> {
    OperationSend {
        sequence: 7,
        turn: 8,
        generation: 2,
        kind: "send_message",
        delivery,
    }
}

#[test]
fn each_recorded_delivery_has_one_state() {
    for (delivery, state) in DELIVERIES {
        assert_eq!(delivery.send_state(), state);
    }
}

#[test]
fn two_records_give_the_state_of_one_send() {
    for (recorded, first) in DELIVERIES {
        for (current, second) in DELIVERIES {
            let expected = match (first, second) {
                (SendState::Received, _) => SendState::Received,
                (SendState::Closed, _) | (_, SendState::Closed) => SendState::Closed,
                (SendState::Unclear, SendState::Fenced) => SendState::Closed,
                (_, state) => state,
            };
            assert_eq!(
                joined_state(command(Some(recorded)), Some(operation(current))),
                expected
            );
        }
        // Without this message's operation only a recorded write is known.
        let alone = if first == SendState::Received {
            SendState::Received
        } else {
            SendState::Closed
        };
        let mut other = operation(DispatchFenced);
        other.sequence += 2;
        let mut control = operation(DispatchFenced);
        control.kind = "steer";
        for current in [None, Some(other), Some(control)] {
            assert_eq!(joined_state(command(Some(recorded)), current), alone);
        }
    }
    // The command has not copied the operation's result yet.
    assert_eq!(
        joined_state(command(None), Some(operation(RecoveryRequired))),
        SendState::Unclear
    );
}

#[test]
fn only_the_same_turn_on_the_same_runtime_is_asked_about() {
    for (current, state) in DELIVERIES {
        assert_eq!(
            asks_runtime(command(None), Some(operation(current))),
            matches!(state, SendState::Fenced | SendState::Unclear)
        );
    }
    let open = operation(RecoveryRequired);
    let (mut turn, mut generation) = (open, open);
    turn.turn += 2;
    generation.generation += 1;
    for current in [None, Some(turn), Some(generation)] {
        assert!(!asks_runtime(command(None), current));
    }
    assert!(!asks_runtime(command(Some(WriteConfirmed)), Some(open)));
    let mut written = command(None);
    written.dispatched = WriteConfirmed;
    assert!(!asks_runtime(written, Some(open)));
}

#[test]
fn a_live_claim_holds_the_question_back_until_both_records_say_that_the_writer_ended() {
    let (fenced, unclear) = (operation(DispatchFenced), operation(RecoveryRequired));
    let copied = command(Some(RecoveryRequired));
    for (claimed_until, ended) in [(None, true), (Some(10), false), (Some(9), true)] {
        assert_eq!(
            asks_now(command(None), Some(fenced), claimed_until, 9),
            ended
        );
        // The command has not copied the result of the operation yet.
        assert_eq!(
            asks_now(command(None), Some(unclear), claimed_until, 9),
            ended
        );
        assert!(asks_now(copied, Some(unclear), claimed_until, 9));
        // The other conditions of the question stay.
        let mut turn = unclear;
        turn.turn += 2;
        for current in [None, Some(turn), Some(fenced)] {
            assert!(!asks_now(copied, current, claimed_until, 9));
        }
        assert!(!asks_now(
            command(Some(WriteConfirmed)),
            Some(unclear),
            claimed_until,
            9
        ));
    }
}

#[test]
fn a_seal_ends_only_the_send_that_it_proves() {
    let end = |current, seal| settled_end(command(None), Some(current), seal);
    let mut turn = operation(RecoveryRequired);
    turn.turn += 2;
    let mut other = operation(RecoveryRequired);
    other.sequence += 2;
    for bits in 0..16 {
        let seal = SealCheck {
            unwritten: bits & 1 != 0,
            stopped: bits & 2 != 0,
            interrupted: bits & 4 != 0,
            partial: bits & 8 != 0,
        };
        let stopped = if seal.stopped {
            SendEnd::Stopped
        } else {
            SendEnd::Open
        };
        let unread = if seal.unwritten && !seal.interrupted && !seal.partial {
            SendEnd::NotReceived
        } else {
            stopped
        };
        for open in [DispatchFenced, RecoveryRequired] {
            assert_eq!(end(operation(open), seal), unread);
        }
        // A changed turn cannot be proved unread, and other work stays as it is.
        assert_eq!(end(turn, seal), stopped);
        assert_eq!(end(operation(WriteConfirmed), seal), stopped);
        assert_eq!(end(other, seal), SendEnd::Open);
        assert_eq!(end(operation(PreWriteFailed), seal), SendEnd::Open);
    }
}

#[test]
fn a_seal_settles_only_with_an_end_and_its_own_output() {
    for bits in 0..16 {
        let output = SealedOutputCheck {
            agrees: bits & 1 != 0,
            partial: bits & 2 != 0,
            through: bits & 4 != 0,
            dated: bits & 8 != 0,
        };
        let usable = matches!(bits, 9 | 13 | 15);
        assert_eq!(seal_settles(SendEnd::NotReceived, output), usable);
        assert_eq!(seal_settles(SendEnd::Stopped, output), usable);
        assert!(!seal_settles(SendEnd::Open, output));
    }
}

#[test]
fn only_a_stopped_open_send_keeps_the_evidence_of_its_prompt() {
    for (delivery, _) in DELIVERIES {
        let open = matches!(delivery, DispatchFenced | RecoveryRequired);
        let current = operation(delivery);
        assert_eq!(
            keeps_prompt(SendEnd::Stopped, command(None), Some(current)),
            open
        );
        for end in [SendEnd::NotReceived, SendEnd::Open] {
            assert!(!keeps_prompt(end, command(None), Some(current)));
        }
        let mut control = current;
        control.sequence += 2;
        assert!(!keeps_prompt(
            SendEnd::Stopped,
            command(None),
            Some(control)
        ));
    }
    assert!(!keeps_prompt(SendEnd::Stopped, command(None), None));
}
