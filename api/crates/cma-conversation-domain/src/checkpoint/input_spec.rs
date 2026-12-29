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

pub open spec fn queue_stable_filter(queue: Seq<QueuedOwnerMessage>, sequence: u64) -> Seq<QueuedOwnerMessage> {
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
            &&& after == queue_stable_filter(before, sequence)
        },
    }
}

proof fn filter_without_match(
    before: Seq<QueuedOwnerMessage>, sequence: u64, cursor: int, after: Seq<QueuedOwnerMessage>,
)
    requires 0 <= cursor < before.len(), before[cursor].sequence == sequence,
        after == before.remove(cursor),
    ensures queue_stable_filter(after, sequence) == queue_stable_filter(before, sequence),
{
    let keep = |entry: QueuedOwnerMessage| entry.sequence != sequence;
    let prefix = before.take(cursor);
    let suffix = before.skip(cursor + 1);
    let matched = seq![before[cursor]];
    assert(after =~= prefix + suffix);
    assert(before =~= (prefix + matched) + suffix);
    reveal_with_fuel(Seq::filter, 2);
    assert(matched.last() == before[cursor]);
    assert(matched.drop_last() =~= Seq::empty());
    assert(matched.filter(keep) =~= Seq::empty());
    Seq::filter_distributes_over_add(prefix, suffix, keep);
    Seq::filter_distributes_over_add(prefix, matched, keep);
    Seq::filter_distributes_over_add(prefix + matched, suffix, keep);
    assert(prefix.filter(keep) + matched.filter(keep) =~= prefix.filter(keep));
}

proof fn filter_all_kept(entries: Seq<QueuedOwnerMessage>, sequence: u64)
    requires no_earlier_owner(entries, sequence, entries.len() as int),
    ensures queue_stable_filter(entries, sequence) == entries,
    decreases entries.len(),
{
    reveal(Seq::filter);
    if entries.len() > 0 {
        let prefix = entries.drop_last();
        assert forall|index: int| 0 <= index < prefix.len() implies
            (#[trigger] prefix[index]).sequence != sequence by {
            assert(prefix[index] == entries[index]);
        }
        filter_all_kept(prefix, sequence);
        assert(entries.last() == entries[entries.len() - 1]);
        assert(prefix.push(entries.last()) =~= entries);
    }
}
}
