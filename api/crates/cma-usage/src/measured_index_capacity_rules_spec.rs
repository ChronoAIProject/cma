verus! {
pub open spec fn measured_index_partition_rule(first: u8, second: u8, partition: (u8, u8)) -> bool {
    &&& partition.0 as int == first as int % 64
    &&& partition.1 as int == second as int % 64
}

pub open spec fn measured_index_segment_bit_rule(segment: u8, bit: Option<u64>) -> bool {
    &&& (segment < 64 ==> bit == Some(1u64 << segment))
    &&& (64 <= segment ==> bit.is_none())
}

pub open spec fn measured_index_register_permit_rule(
    registered: u64, segment: u8, next: Option<u64>,
) -> bool {
    let bit = 1u64 << segment;
    &&& (next.is_some() == (segment < 64 && registered & bit == 0))
    &&& (next.is_some() ==> next.unwrap() == registered | bit)
}

pub open spec fn measured_index_select_permit_rule(
    registered: u64, segment: u8, used: Option<usize>, capacity: usize,
    choice: Result<Option<IndexedPermit>, ()>,
) -> bool {
    let allocated = registered & (1u64 << segment) != 0;
    let free = segment < 64 && !allocated && used.is_none();
    let spend = segment < 64 && allocated && used.is_some()
        && 1 <= used.unwrap() && used.unwrap() < capacity;
    let full = segment < 64 && allocated && used == Some(capacity);
    match choice {
        Ok(Some(IndexedPermit::Register(id))) => free && id == segment,
        Ok(Some(IndexedPermit::Spend { segment: id, used: retained })) =>
            spend && id == segment && Some(retained) == used,
        Ok(None) => full,
        Err(_) => !free && !spend && !full,
    }
}

pub open spec fn measured_index_usage_row_rule(
    registered: u64, segment: u8, used: usize, capacity: usize, valid: bool,
) -> bool {
    valid == (segment < 64 && registered & (1u64 << segment) != 0 && 1 <= used <= capacity)
}

pub open spec fn measured_index_remaining(registered: u64, used: Seq<(u8, usize)>) -> u64
    decreases used.len(),
{
    if used.len() == 0 {
        registered
    } else {
        measured_index_remaining(registered, used.drop_last()) & !(1u64 << used.last().0)
    }
}

pub open spec fn measured_index_usage_matches_rule(
    registered: u64, usage: &[(u8, usize)], capacity: usize, valid: bool,
) -> bool {
    let covers_permits = measured_index_remaining(registered, usage@) == 0;
    let exact_rows = forall |i: int| 0 <= i < usage@.len() ==> measured_index_usage_row_rule(
        measured_index_remaining(registered, usage@.take(i)),
        (#[trigger] usage@[i]).0, usage@[i].1, capacity, true);
    &&& (covers_permits && exact_rows ==> valid)
    &&& (valid ==> covers_permits && exact_rows)
}

pub open spec fn measured_index_slot(offset: u8, distance: int) -> int {
    (offset as int + distance) % 64
}

pub open spec fn measured_index_full_permit_prefix(
    registered: u64, offset: u8, usage: &[Option<usize>], capacity: usize, count: int,
) -> bool {
    forall |distance: int| 0 <= distance < count ==> measured_index_select_permit_rule(
        registered, measured_index_slot(offset, distance) as u8,
        #[trigger] usage@[measured_index_slot(offset, distance)], capacity, Ok(None))
}

pub open spec fn measured_index_first_permit_rule(
    registered: u64, offset: u8, usage: &[Option<usize>], capacity: usize,
    choice: Result<Option<IndexedPermit>, ()>,
) -> bool {
    if offset >= 64 || usage@.len() != 64 {
        choice is Err
    } else if choice matches Ok(None) {
        measured_index_full_permit_prefix(registered, offset, usage, capacity, 64)
    } else {
        exists |distance: int| 0 <= distance < 64
            && measured_index_full_permit_prefix(registered, offset, usage, capacity, distance)
            && measured_index_select_permit_rule(
                registered, measured_index_slot(offset, distance) as u8,
                #[trigger] usage@[measured_index_slot(offset, distance)], capacity, choice)
    }
}

pub open spec fn measured_index_day_count_rule(days: usize, capacity: usize, valid: bool) -> bool {
    valid == (days <= capacity)
}

pub open spec fn measured_index_day_admission_rule(
    days: usize, capacity: usize, present: bool, admission: IndexedDayAdmission,
) -> bool {
    match admission {
        IndexedDayAdmission::Invalid => days > capacity,
        IndexedDayAdmission::Retained => days <= capacity && present,
        IndexedDayAdmission::Full => days == capacity && !present,
        IndexedDayAdmission::Register => days < capacity && !present,
    }
}

pub open spec fn measured_index_days_match_rule(
    expected: &[u64], observed: &[u64], limit: usize, same: bool,
) -> bool {
    let exact_days = expected@ =~= observed@;
    &&& (expected@.len() <= limit && exact_days ==> same)
    &&& (same ==> expected@.len() <= limit && exact_days)
}
}
