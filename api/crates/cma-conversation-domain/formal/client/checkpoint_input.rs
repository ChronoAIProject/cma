use cma_conversation_domain::checkpoint::input::*;
use vstd::prelude::*;

verus! {
pub fn check_adjacency(expected: Option<u64>, sequence: u64) {
    let accepted = is_adjacent_entry(expected, sequence);
    assert(accepted == match expected { None => true, Some(bound) => bound == sequence }); // checks adjacent_entry_rule with checkpoint_input::check_adjacency in checkpoint_input::steering_rejects_wrong_sequence_before_timestamp_and_preserves_bounds
}

pub fn check_owner_steering(expected: Option<u64>, fence_at: Option<&str>, sequence: u64, appended_at: &str) {
    let actual = owner_steering(expected, fence_at, sequence, appended_at);
    let ghost wanted = match (expected, fence_at) {
        (None, _) => Ok(false),
        (Some(value), _) if value != sequence => Err(InputError::MissingSteeringOwner),
        (Some(_), Some(time)) if time@ == appended_at@ => Ok(true),
        _ => Err(InputError::SteeringTimestampMismatch),
    };
    assert(actual == wanted); // checks owner_steering_rule with checkpoint_input::check_owner_steering in checkpoint_input::steering_rejects_wrong_sequence_before_timestamp_and_preserves_bounds
}

pub fn check_owner_target(active: bool, owner: bool, count: u64, steering: bool) {
    let selected = owner_message_target(active, owner, count, steering);
    let ghost wanted = match (active, steering, owner, count) {
        (false, _, _, _) => Ok(OwnerMessageTarget::Queue),
        (true, true, _, _) => Ok(OwnerMessageTarget::Steering),
        (true, false, false, 0) => Ok(OwnerMessageTarget::Initial),
        _ => Err(InputError::InvalidOwnerMessage),
    };
    assert(selected == wanted); // checks owner_message_target_rule with checkpoint_input::check_owner_target in checkpoint_input::message_order_preserves_owner_admission_and_saturates_agent_count
}

pub fn check_agent_count(active: bool, owner: bool, fence: Option<u64>, count: u64) {
    let result = agent_message_count(active, owner, fence, count);
    let ghost next = if count == u64::MAX { count as int } else { (count as int) + 1 };
    assert(if active && owner && fence.is_none() { result.is_ok() && result->Ok_0 as int == next } else { result == Err(InputError::MissingOwnerTurn) }); // checks agent_message_count_rule with checkpoint_input::check_agent_count in checkpoint_input::message_order_preserves_owner_admission_and_saturates_agent_count
}

pub fn check_steering_successor(operation: u64, sequence: u64, owner: bool) {
    let result = steering_successor(operation, sequence, owner);
    let ghost wanted = if operation != sequence || !owner {
        Err(InputError::InvalidSteeringFence)
    } else if sequence == u64::MAX {
        Err(InputError::SequenceConflict)
    } else {
        Ok((sequence + 1) as u64)
    };
    assert(result == wanted); // checks steering_successor_rule with checkpoint_input::check_steering_successor in checkpoint_input::steering_rejects_wrong_sequence_before_timestamp_and_preserves_bounds
}

pub fn check_queued_index(queue: &[QueuedOwnerMessage], sequence: u64) {
    let result = queued_owner_index(queue, sequence);
    let ghost any = exists|i: int| 0 <= i < queue@.len() && (#[trigger] queue@[i]).sequence == sequence;
    let ghost earliest = match result {
        Some(i) => (i as int) < queue@.len() && queue@[i as int].sequence == sequence
            && forall|j: int| 0 <= j < i ==> (#[trigger] queue@[j]).sequence != sequence,
        None => !any,
    };
    assert(earliest && result.is_some() == any); // checks queued_owner_rule with checkpoint_input::check_queued_index in checkpoint_input::queued_input_uses_first_match_and_preserves_retained_wire_order
}

pub fn check_queued_retention(entry: u64, sequence: u64) {
    let retained = retain_queued_owner(entry, sequence);
    assert(retained == (entry < sequence || entry > sequence)); // checks retain_queued_owner_rule with checkpoint_input::check_queued_retention in checkpoint_input::queued_input_uses_first_match_and_preserves_retained_wire_order
}

pub fn check_take_queued(queue: &mut Vec<QueuedOwnerMessage>, sequence: u64) {
    let ghost before = queue@;
    let found = queued_owner_index(queue, sequence);
    let chosen = take_queued_owner(queue, sequence);
    let ghost wanted = match found {
        None => chosen.is_none() && queue@ == before,
        Some(index) => chosen == Some(before[index as int])
            && queue@ == before.filter(|entry: QueuedOwnerMessage| entry.sequence != sequence),
    };
    proof {
        if let (Some(first), Some(message)) = (found, &chosen) {
            let selected = choose|other: usize| queued_owner_rule(before, sequence, Some(other))
                && *message == before[other as int];
            if selected < first {
                assert(before[selected as int].sequence == sequence);
            } else if first < selected {
                assert(before[first as int].sequence == sequence);
            }
            assert(first == selected);
        }
    }
    assert(wanted); // checks take_queued_owner_rule with checkpoint_input::check_take_queued in checkpoint_input::queued_input_uses_first_match_and_preserves_retained_wire_order
}
}
