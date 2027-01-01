use cma_sandbox_domain::open_send_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_send_end() {
    let silent = send_end(SendState::Unclear, RuntimeProof::Missing);
    assert(silent is Open); // checks send_end_rule with open_send_client::check_send_end in open_send::only_the_runtimes_proof_ends_an_unconfirmed_send
    let unclear = send_end(SendState::Unclear, RuntimeProof::NeverReceived);
    assert(unclear is NotReceived);
    let fenced = send_end(SendState::Fenced, RuntimeProof::NeverReceived);
    assert(fenced is NotReceived);
    let written = send_end(SendState::Received, RuntimeProof::NeverReceived);
    assert(written is Open);
    let closed = send_end(SendState::Closed, RuntimeProof::Stopped);
    assert(closed is Open);
    let stopped = send_end(SendState::Received, RuntimeProof::Stopped);
    assert(stopped is Stopped);
}

pub fn check_awaits_proof() {
    let unclear = awaits_proof(SendState::Unclear);
    assert(unclear); // checks awaits_proof_rule with open_send_client::check_awaits_proof in open_send::a_confirmed_or_closed_send_waits_for_no_proof
    let fenced = awaits_proof(SendState::Fenced);
    assert(fenced);
    let written = awaits_proof(SendState::Received);
    assert(!written);
    let closed = awaits_proof(SendState::Closed);
    assert(!closed);
}

pub fn check_turn_check() {
    let unclear = turn_check(true, false, false, SendState::Unclear);
    assert(unclear is Ask); // checks turn_check_rule with open_send_client::check_turn_check in open_send::an_open_send_is_asked_about_without_the_right_to_stop
    let fenced = turn_check(true, false, false, SendState::Fenced);
    assert(fenced is Ask);
    let running = turn_check(true, false, false, SendState::Received);
    assert(running is Observe);
    let requested = turn_check(true, false, true, SendState::Received);
    assert(requested is Stop);
    let automatic = turn_check(true, true, false, SendState::Unclear);
    assert(automatic is Stop);
    let absent = turn_check(false, true, true, SendState::Unclear);
    assert(absent is Observe);
}

fn command_send(observed: Option<AgentOperationDelivery>) -> (send: CommandSend)
    ensures
        send.sequence == 7,
        send.turn == 8,
        send.generation == 2,
        send.dispatched is DispatchFenced,
        send.observed == observed,
{
    CommandSend {
        sequence: 7,
        turn: 8,
        generation: 2,
        dispatched: AgentOperationDelivery::DispatchFenced,
        observed,
    }
}

fn operation_send(sequence: u64, turn: u64, generation: u64) -> (send: OperationSend<'static>)
    ensures
        send.sequence == sequence,
        send.turn == turn,
        send.generation == generation,
        send.kind@ == "send_message"@,
        send.delivery is RecoveryRequired,
{
    OperationSend {
        sequence,
        turn,
        generation,
        kind: "send_message",
        delivery: AgentOperationDelivery::RecoveryRequired,
    }
}

pub fn check_delivery_state() {
    let unclear = AgentOperationDelivery::RecoveryRequired.send_state();
    assert(unclear is Unclear); // checks delivery_state_rule with open_send_client::check_delivery_state in open_send::each_recorded_delivery_has_one_state
    let fenced = AgentOperationDelivery::DispatchFenced.send_state();
    assert(fenced is Fenced);
    let written = AgentOperationDelivery::WriteConfirmed.send_state();
    assert(written is Received);
    let executed = AgentOperationDelivery::ExecutionObserved.send_state();
    assert(executed is Received);
    let failed = AgentOperationDelivery::PreWriteFailed.send_state();
    assert(failed is Closed);
    let lost = AgentOperationDelivery::RuntimeLost.send_state();
    assert(lost is Closed);
}

pub fn check_joined_state() {
    let lagging = joined_state(command_send(None), Some(operation_send(7, 8, 2)));
    assert(lagging is Unclear); // checks joined_state_rule with open_send_client::check_joined_state in open_send::two_records_give_the_state_of_one_send
    let other = joined_state(command_send(None), Some(operation_send(9, 8, 2)));
    assert(other is Closed);
    proof {
        reveal_strlit("steer");
        reveal_strlit("send_message");
    }
    let control = OperationSend {
        sequence: 7,
        turn: 8,
        generation: 2,
        kind: "steer",
        delivery: AgentOperationDelivery::RecoveryRequired,
    };
    assert(control.kind@.len() != "send_message"@.len());
    let control = joined_state(command_send(None), Some(control));
    assert(control is Closed);
    let absent = joined_state(command_send(None), None);
    assert(absent is Closed);
    let written = joined_state(
        command_send(Some(AgentOperationDelivery::WriteConfirmed)),
        Some(operation_send(7, 8, 2)),
    );
    assert(written is Received);
}

pub fn check_asks_runtime() {
    let open = asks_runtime(command_send(None), Some(operation_send(7, 8, 2)));
    assert(open); // checks asks_runtime_rule with open_send_client::check_asks_runtime in open_send::only_the_same_turn_on_the_same_runtime_is_asked_about
    let turn = asks_runtime(command_send(None), Some(operation_send(7, 10, 2)));
    assert(!turn);
    let generation = asks_runtime(command_send(None), Some(operation_send(7, 8, 3)));
    assert(!generation);
    let written = asks_runtime(
        command_send(Some(AgentOperationDelivery::WriteConfirmed)),
        Some(operation_send(7, 8, 2)),
    );
    assert(!written);
}

pub fn check_asks_now() {
    let copied = Some(AgentOperationDelivery::RecoveryRequired);
    let ended = asks_now(command_send(copied), Some(operation_send(7, 8, 2)), Some(10), 9);
    assert(ended); // checks asks_now_rule with open_send_client::check_asks_now in open_send::a_live_claim_holds_the_question_back_until_both_records_say_that_the_writer_ended
    let behind = asks_now(command_send(None), Some(operation_send(7, 8, 2)), Some(10), 9);
    assert(!behind);
    let expired = asks_now(command_send(None), Some(operation_send(7, 8, 2)), Some(9), 9);
    assert(expired);
    let free = asks_now(command_send(None), Some(operation_send(7, 8, 2)), None, 9);
    assert(free);
    let turn = asks_now(command_send(copied), Some(operation_send(7, 10, 2)), None, 9);
    assert(!turn);
}

pub fn check_settled_end() {
    let unwritten = SealCheck {
        unwritten: true,
        stopped: false,
        interrupted: false,
        partial: false,
    };
    let refused = settled_end(command_send(None), Some(operation_send(7, 8, 2)), unwritten);
    assert(refused is NotReceived); // checks settled_end_rule with open_send_client::check_settled_end in open_send::a_seal_ends_only_the_send_that_it_proves
    let partial = SealCheck { unwritten: true, stopped: false, interrupted: false, partial: true };
    let partial = settled_end(command_send(None), Some(operation_send(7, 8, 2)), partial);
    assert(partial is Open);
    let interrupted = SealCheck {
        unwritten: true,
        stopped: true,
        interrupted: true,
        partial: false,
    };
    let interrupted = settled_end(
        command_send(None),
        Some(operation_send(7, 8, 2)),
        interrupted,
    );
    assert(interrupted is Stopped);
    let silent = SealCheck { unwritten: false, stopped: false, interrupted: false, partial: false };
    let silent = settled_end(command_send(None), Some(operation_send(7, 8, 2)), silent);
    assert(silent is Open);
    let other = SealCheck { unwritten: true, stopped: true, interrupted: false, partial: false };
    let other = settled_end(command_send(None), Some(operation_send(9, 8, 2)), other);
    assert(other is Open);
}

pub fn check_seal_settles() {
    let whole = SealedOutputCheck { agrees: true, partial: false, through: false, dated: true };
    let stopped = seal_settles(SendEnd::Stopped, whole);
    assert(stopped); // checks seal_settles_rule with open_send_client::check_seal_settles in open_send::a_seal_settles_only_with_an_end_and_its_own_output
    let refused = seal_settles(SendEnd::NotReceived, whole);
    assert(refused);
    let open = seal_settles(SendEnd::Open, whole);
    assert(!open);
    let other = seal_settles(SendEnd::Stopped, SealedOutputCheck { agrees: false, ..whole });
    assert(!other);
    let uncovered = seal_settles(SendEnd::Stopped, SealedOutputCheck { partial: true, ..whole });
    assert(!uncovered);
    let covered = seal_settles(
        SendEnd::Stopped,
        SealedOutputCheck { partial: true, through: true, ..whole },
    );
    assert(covered);
    let undated = seal_settles(SendEnd::Stopped, SealedOutputCheck { dated: false, ..whole });
    assert(!undated);
}

pub fn check_keeps_prompt() {
    let this = Some(operation_send(7, 8, 2));
    let stopped = keeps_prompt(SendEnd::Stopped, command_send(None), this);
    assert(stopped); // checks keeps_prompt_rule with open_send_client::check_keeps_prompt in open_send::only_a_stopped_open_send_keeps_the_evidence_of_its_prompt
    let refused = keeps_prompt(SendEnd::NotReceived, command_send(None), this);
    assert(!refused);
    let control = keeps_prompt(SendEnd::Stopped, command_send(None), Some(operation_send(9, 8, 2)));
    assert(!control);
    let absent = keeps_prompt(SendEnd::Stopped, command_send(None), None);
    assert(!absent);
}

} // verus!
