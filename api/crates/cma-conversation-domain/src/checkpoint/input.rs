//! Owner-message queue, steering fences and turn input order.
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("input_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
pub struct QueuedOwnerMessage {
    pub sequence: u64,
    pub content_sha256: String,
    pub nonempty: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerMessageTarget {
    Queue,
    Initial,
    Steering,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputError {
    MissingSteeringOwner,
    SteeringTimestampMismatch,
    InvalidOwnerMessage,
    MissingOwnerTurn,
    InvalidSteeringFence,
    SequenceConflict,
}

// Rule — An outstanding steering fence allows only its exact successor sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures adjacent_entry_rule(expected, sequence, result)))]
pub fn is_adjacent_entry(expected: Option<u64>, sequence: u64) -> bool {
    match expected {
        Some(expected) => expected == sequence,
        None => true,
    }
}

// Rule — An owner message consumes the fence only at the expected sequence and timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_steering_rule(expected, fence_at, sequence, appended_at, result)))]
pub fn owner_steering(
    expected: Option<u64>,
    fence_at: Option<&str>,
    sequence: u64,
    appended_at: &str,
) -> Result<bool, InputError> {
    match expected {
        None => Ok(false),
        Some(expected) if expected != sequence => Err(InputError::MissingSteeringOwner),
        Some(_) => match fence_at {
            Some(fence_at) if fence_at == appended_at => Ok(true),
            _ => Err(InputError::SteeringTimestampMismatch),
        },
    }
}

// Rule — Queue owner input outside a turn. Within a turn, steering can follow other input, while the initial owner message must precede every message.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures owner_message_target_rule(active, owner_seen, agent_messages, steering, result)))]
pub fn owner_message_target(
    active: bool,
    owner_seen: bool,
    agent_messages: u64,
    steering: bool,
) -> Result<OwnerMessageTarget, InputError> {
    if !active {
        Ok(OwnerMessageTarget::Queue)
    } else if steering {
        Ok(OwnerMessageTarget::Steering)
    } else if owner_seen || agent_messages > 0 {
        Err(InputError::InvalidOwnerMessage)
    } else {
        Ok(OwnerMessageTarget::Initial)
    }
}

// Rule — An active owner turn with no pending fence accepts an Agent message and increments its count with saturation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_message_count_rule(active, owner_seen, expected, count, result)))]
pub fn agent_message_count(
    active: bool,
    owner_seen: bool,
    expected: Option<u64>,
    count: u64,
) -> Result<u64, InputError> {
    if !active || !owner_seen || expected.is_some() {
        return Err(InputError::MissingOwnerTurn);
    }
    Ok(count.saturating_add(1))
}

// Rule — An owner turn's steering fence names the exact event sequence and reserves its immediate successor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures steering_successor_rule(operation, sequence, owner_seen, result)))]
pub fn steering_successor(
    operation: u64,
    sequence: u64,
    owner_seen: bool,
) -> Result<u64, InputError> {
    if operation != sequence || !owner_seen {
        return Err(InputError::InvalidSteeringFence);
    }
    sequence.checked_add(1).ok_or(InputError::SequenceConflict)
}

// Rule — Return the first queued entry with the requested sequence, if there is one.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures queued_owner_rule(queue@, sequence, result)))]
pub fn queued_owner_index(queue: &[QueuedOwnerMessage], sequence: u64) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant index <= queue.len(), no_earlier_owner(queue@, sequence, index as int), decreases queue.len() - index))]
    while index < queue.len() {
        if queue[index].sequence == sequence {
            return Some(index);
        }
        index += 1;
    }
    None
}

// Rule — Retain an entry exactly when it belongs to a different queued sequence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retain_queued_owner_rule(entry, sequence, result)))]
pub fn retain_queued_owner(entry: u64, sequence: u64) -> bool {
    entry != sequence
}

// Rule — Return the first matching queued entry and remove every entry of that sequence, preserving retained order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures take_queued_owner_rule(old(queue)@, sequence, final(queue)@, result)))]
pub fn take_queued_owner(
    queue: &mut Vec<QueuedOwnerMessage>,
    sequence: u64,
) -> Option<QueuedOwnerMessage> {
    let first = queued_owner_index(queue, sequence)?;
    let original_len = queue.len();
    let mut original = Vec::with_capacity(original_len - 1);
    std::mem::swap(queue, &mut original);
    let mut result = None;
    let mut cursor = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        items =>
        invariant
            queued_owner_rule(old(queue)@, sequence, Some(first)),
            original_len == old(queue)@.len(),
            cursor <= original_len,
            vstd::std_specs::iter::IteratorSpec::remaining(&items.iter) == old(queue)@.skip(cursor as int),
            queue@ == kept_owner_messages(old(queue)@.take(cursor as int), sequence),
            result == if cursor > first { Some(old(queue)@[first as int]) } else { None },
        ensures cursor == old(queue)@.len(),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&items.iter).len()
    ))]
    for entry in original {
        if cursor == first {
            result = Some(entry);
        } else if retain_queued_owner(entry.sequence, sequence) {
            queue.push(entry);
        }
        cursor += 1;
    }
    result
}
