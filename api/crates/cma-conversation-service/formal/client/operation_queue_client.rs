use vstd::prelude::*;
use cma_conversation_service::operation_outcome::rules::WriteReply;
use cma_conversation_service::operation_queue::rules::*;

verus! {

pub fn check_queue_parent(agent: AgentBinding<'_>, parent: Parent<'_>) {
    let original = AgentBinding { sandbox: "a", owner: "x" };
    let foreign = Parent { sandbox: "a", owner: "y", status: SandboxStatus::Paused };
    proof! { reveal_strlit("x"); reveal_strlit("y"); }
    let refused = queue_parent(original, foreign);
    assert(refused is Missing); // checks queue_parent_rule with operation_queue_client::check_queue_parent in operation_queue::queue_requires_current_parent_and_exact_fifo_head
    let admitted = queue_parent(original, Parent { owner: "x", status: SandboxStatus::Active, ..foreign });
    assert(admitted is Current);
    let result = queue_parent(agent, parent);
    assert(result is Current ==> agent.owner@ == parent.owner@ && agent.sandbox@ == parent.sandbox@ && parent.status is Active);
}

pub fn check_queue_positions(items: &[Item<'_>], sequence: u64) {
    let item = Item { sequence: 9, state: QueuedMessageState::DispatchFenced, payload: "x", fenced_at: None };
    let rows = [Item { sequence: 7, state: QueuedMessageState::Delivered, ..item }, item, Item { sequence: 9, ..item }];
    let found = queue_positions(&rows, 9);
    assert(found.first == Some(1) && found.requested == Some(1)); // checks queue_positions_rule with operation_queue_client::check_queue_positions in operation_queue::queue_requires_current_parent_and_exact_fifo_head
    let result = queue_positions(items, sequence);
    assert(result.first is Some ==> !(items@[result.first->Some_0 as int].state is Delivered));
    assert(result.requested is Some ==> items@[result.requested->Some_0 as int].sequence == sequence);
    assert(result.first is None ==> forall|i: int| 0 <= i < items@.len() ==> (#[trigger] items@[i]).state is Delivered);
}

pub fn check_queue_dispatch(agent: Dispatch, items: &[Item<'_>], sequence: u64) {
    let idle = Dispatch { status: AgentStatus::Ready, active_turn: None, settled: true, stop_requested: false, delivery: None };
    let row = Item { sequence: 4, state: QueuedMessageState::Queued, payload: "p", fenced_at: None };
    let blocked = queue_dispatch(Dispatch { delivery: Some(AgentOperationDelivery::RecoveryRequired), ..idle }, &[row], 4);
    assert(blocked is Conflict); // checks queue_dispatch_rule with operation_queue_client::check_queue_dispatch in operation_queue::queue_requires_current_parent_and_exact_fifo_head
    let allowed = queue_dispatch(idle, &[row], 4);
    assert(allowed == DispatchPlan::Fence(0));
    let delivered = Item { state: QueuedMessageState::Delivered, ..row };
    let duplicate = queue_dispatch(idle, &[delivered, row], 4);
    assert(duplicate == DispatchPlan::Fence(0));
    let result = queue_dispatch(agent, items, sequence);
    assert(result is Fence ==> agent.status is Ready && agent.active_turn is None && !agent.stop_requested && agent.settled);
    if let DispatchPlan::Fence(index) = result {
        assert(items@[index as int].sequence == sequence);
        assert(forall|i: int| 0 <= i < index ==> (#[trigger] items@[i]).sequence != sequence);
    }
}

pub fn check_queue_settlement(items: &[Item<'_>], sequence: Option<u64>, send: WriteReply) {
    let recovery = Item { sequence: 4, state: QueuedMessageState::RecoveryRequired, payload: "text", fenced_at: Some("time") };
    let queued = Item { state: QueuedMessageState::Queued, ..recovery };
    let fenced = Item { state: QueuedMessageState::DispatchFenced, ..recovery };
    let recovered = queue_settlement(&[recovery], Some(4), WriteReply::Confirmed);
    assert(matches!(recovered, QueueSettlement::Deliver(0))); // checks queue_settlement_rule with operation_queue_client::check_queue_settlement in operation_queue::queue_settlement_requires_the_original_row
    let overwritten = queue_settlement(&[queued, fenced], Some(4), WriteReply::Confirmed);
    assert(overwritten is Replaced);
    let unconfirmed = queue_settlement(&[recovery], Some(4), WriteReply::Unwritten);
    assert(unconfirmed is Replaced);
    let result = queue_settlement(items, sequence, send);
    if let QueueSettlement::Deliver(index) = result {
        assert(send is Confirmed && sequence == Some(items@[index as int].sequence));
        assert(forall|i: int| 0 <= i < index ==> (#[trigger] items@[i]).sequence != sequence->Some_0);
    }
}

pub fn check_queue_sequences(previous: u64) {
    use cma_conversation_service::operation_queue::rules::{queue_sequences, QueueSequenceError};

    let one_left = u64::MAX - 1;
    let turn_full = queue_sequences(one_left);
    assert(turn_full == Err(QueueSequenceError::TurnOverflow)); // checks queue_sequences_rule with operation_queue_client::check_queue_sequences in operation_queue::queue_sequences_preserve_both_overflow_refusals
    let operation_full = queue_sequences(u64::MAX);
    assert(operation_full == Err(QueueSequenceError::OperationOverflow));
    let last_pair = queue_sequences(u64::MAX - 2);
    assert(last_pair == Ok((one_left, u64::MAX)));
    match queue_sequences(previous) {
        Ok((operation, turn)) => assert(previous < operation && turn as int - operation as int == 1),
        Err(_) => assert(previous >= u64::MAX - 1),
    }
}

}
