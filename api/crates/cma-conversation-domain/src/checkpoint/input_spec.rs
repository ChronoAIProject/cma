verus! {
pub open spec fn adjacent_entry_rule(expected: Option<u64>, sequence: u64, result: bool) -> bool {
    result == (expected.is_none() || expected == Some(sequence))
}

pub open spec fn owner_steering_rule(
    expected: Option<u64>, fence_at: Option<&str>, sequence: u64, appended_at: &str,
    result: Result<bool, InputError>,
) -> bool {
    let exact_timestamp = fence_at.is_some() && fence_at->Some_0@ == appended_at@;
    &&& (result == Ok(false)) == expected.is_none()
    &&& (result == Ok(true)) == (expected == Some(sequence) && exact_timestamp)
    &&& (result == Err(InputError::MissingSteeringOwner)) ==
        (expected.is_some() && expected != Some(sequence))
    &&& (result == Err(InputError::SteeringTimestampMismatch)) ==
        (expected == Some(sequence) && !exact_timestamp)
}

pub open spec fn owner_message_target_rule(
    active: bool, owner_seen: bool, agent_messages: u64, steering: bool,
    result: Result<OwnerMessageTarget, InputError>,
) -> bool {
    let first = !owner_seen && agent_messages == 0;
    &&& (result == Ok(OwnerMessageTarget::Queue)) == !active
    &&& (result == Ok(OwnerMessageTarget::Steering)) == (active && steering)
    &&& (result == Ok(OwnerMessageTarget::Initial)) == (active && !steering && first)
    &&& (result == Err(InputError::InvalidOwnerMessage)) == (active && !steering && !first)
}

pub open spec fn agent_message_count_rule(
    active: bool, owner_seen: bool, expected: Option<u64>, count: u64,
    result: Result<u64, InputError>,
) -> bool {
    if active && owner_seen && expected.is_none() {
        result.is_ok() && result->Ok_0 as int == if (count as int) + 1 <= u64::MAX {
            (count as int) + 1
        } else {
            u64::MAX as int
        }
    } else {
        result == Err(InputError::MissingOwnerTurn)
    }
}

pub open spec fn steering_successor_rule(
    operation: u64, sequence: u64, owner_seen: bool, result: Result<u64, InputError>,
) -> bool {
    let valid = operation == sequence && owner_seen;
    let successor = (sequence as int) + 1;
    &&& (result == Err(InputError::InvalidSteeringFence)) == !valid
    &&& (result == Err(InputError::SequenceConflict)) == (valid && successor > u64::MAX)
    &&& result.is_ok() == (valid && successor <= u64::MAX)
    &&& result.is_ok() ==> result->Ok_0 as int == successor
}

pub open spec fn no_earlier_owner(queue: Seq<QueuedOwnerMessage>, sequence: u64, end: int) -> bool {
    forall|index: int| 0 <= index < end ==> (#[trigger] queue[index]).sequence != sequence
}

pub open spec fn queued_owner_rule(
    queue: Seq<QueuedOwnerMessage>, sequence: u64, index: Option<usize>,
) -> bool {
    match index {
        None => no_earlier_owner(queue, sequence, queue.len() as int),
        Some(index) => (index as int) < queue.len() && queue[index as int].sequence == sequence
            && no_earlier_owner(queue, sequence, index as int),
    }
}

pub open spec fn retain_queued_owner_rule(entry: u64, sequence: u64, retained: bool) -> bool {
    (entry == sequence) == !retained
}

broadcast use {Seq::lemma_take_succ_push, Seq::lemma_take_len, Seq::lemma_filter_push};

pub open spec fn kept_owner_messages(queue: Seq<QueuedOwnerMessage>, sequence: u64) -> Seq<QueuedOwnerMessage> {
    queue.filter(|entry: QueuedOwnerMessage| entry.sequence != sequence)
}

pub open spec fn take_queued_owner_rule(
    before: Seq<QueuedOwnerMessage>, sequence: u64, after: Seq<QueuedOwnerMessage>,
    returned: Option<QueuedOwnerMessage>,
) -> bool {
    match returned {
        None => no_earlier_owner(before, sequence, before.len() as int) && after == before,
        Some(message) => {
            &&& exists|index: usize| queued_owner_rule(before, sequence, Some(index))
                && message == before[index as int]
            &&& after == kept_owner_messages(before, sequence)
        },
    }
}
}
