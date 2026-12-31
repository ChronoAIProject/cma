verus! {

pub open spec fn import_metadata_rule(
    metadata: usize, bytes: usize, maximum: usize, charged: Charge<usize>,
) -> bool {
    let total = metadata as int + 2 * bytes as int + 512;
    &&& (charged is Overflow <==> total > usize::MAX)
    &&& (charged is Within <==> total <= maximum)
    &&& (charged is Exceeds <==> maximum < total <= usize::MAX)
    &&& (charged is Within ==> charged == Charge::Within(total as usize))
    &&& (charged is Exceeds ==> charged == Charge::Exceeds(total as usize))
}

pub open spec fn import_entry_rule(
    entries: usize, metadata: usize, name: usize, max_entries: usize, max_metadata: usize,
    result: EntryCharge,
) -> bool {
    let count = entries as int + 1;
    let total = metadata as int + 2 * name as int + 512;
    let count_overflow = count > usize::MAX;
    let metadata_overflow = total > usize::MAX;
    let accounted = !count_overflow && !metadata_overflow;
    &&& result.entries == if count_overflow { entries } else { count as usize }
    &&& result.metadata == if accounted { total as usize } else { metadata }
    &&& (result.refusal == Some(EntryRefusal::Overflow) <==> !accounted)
    &&& (result.refusal == Some(EntryRefusal::Entries) <==> accounted && count > max_entries)
    &&& (result.refusal == Some(EntryRefusal::Metadata) <==> accounted && count <= max_entries && total > max_metadata)
    &&& (result.refusal.is_none() <==> accounted && count <= max_entries && total <= max_metadata)
}

pub open spec fn import_read_rule(
    previous: u64, bytes: u64, maximum: u64, charged: Charge<u64>,
) -> bool {
    let total = previous as int + bytes as int;
    &&& (charged is Overflow <==> total > u64::MAX)
    &&& (charged is Within <==> total <= maximum)
    &&& (charged is Exceeds <==> maximum < total <= u64::MAX)
    &&& (charged is Within ==> charged == Charge::Within(total as u64))
    &&& (charged is Exceeds ==> charged == Charge::Exceeds(total as u64))
}

pub open spec fn import_deadline_rule(elapsed: u128, deadline: u128, allowed: bool) -> bool {
    allowed <==> !(deadline < elapsed)
}

}
