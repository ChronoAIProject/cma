verus! {

pub open spec fn owner_allocation_access_rule(admin: bool, result: Result<()>) -> bool {
    match result {
        Ok(()) => admin,
        Err(MetricsError::Forbidden) => !admin,
        _ => false,
    }
}

pub open spec fn owner_allocation_coverage_rule(members: i64, expected: Option<u64>, covered: bool) -> bool {
    covered <==> (expected matches Some(total) && members as int == total as int)
}

pub open spec fn owner_allocation_window_rule(count: usize, cursor_position: Option<usize>, limit: u16, result: Option<(usize, usize)>) -> bool {
    let first = match cursor_position {
        Some(position) => position as int + 1,
        None => 0,
    };
    match result {
        None => first > count,
        Some((start, end)) => {
            let requested_end = first + limit as int + 1;
            &&& start as int == first
            &&& first <= end <= count
            &&& end <= requested_end
            &&& (end == count || end == requested_end)
        }
    }
}

pub open spec fn owner_allocation_identity_rule(owner: &str, row_owner: Option<&str>, source_owner: Option<&str>, rank: Option<i64>, expected_rank: usize, accepted: bool) -> bool {
    let row_matches = row_owner matches Some(row) && row@ == owner@;
    let source_matches = source_owner matches Some(source) && source@ == owner@;
    accepted <==> row_matches && source_matches && rank == Some(expected_rank as i64)
}


pub open spec fn allocation_amount_bits_rule(bits: u64, result: Option<u64>) -> bool {
    let magnitude = (bits as int) % 0x8000_0000_0000_0000;
    let finite = magnitude < 0x7ff0_0000_0000_0000;
    let nonnegative = bits < 0x8000_0000_0000_0000 || magnitude == 0;
    match result {
        Some(amount) => finite && nonnegative && amount == bits,
        None => !finite || !nonnegative,
    }
}

pub open spec fn allocation_cursor_position_rule(
    owners: &[&str], requested: &str, result: Option<usize>,
) -> bool {
    match result {
        Some(position) => {
            &&& position < owners@.len()
            &&& owners@[position as int]@ == requested@
            &&& forall |index: int| 0 <= index < position
                ==> (#[trigger] owners@[index])@ != requested@
        },
        None => forall |index: int| 0 <= index < owners@.len()
            ==> (#[trigger] owners@[index])@ != requested@,
    }
}
pub open spec fn allocation_rank_rule(rank: i64, result: Option<i64>) -> bool {
    match result {
        Some(next) => next as int == rank as int + 1,
        None => rank == i64::MAX,
    }
}

pub open spec fn allocation_limit_rule(
    limit: Option<u16>, cursor_length: Option<usize>, result: Option<u16>,
) -> bool {
    let requested = if limit is Some { limit->Some_0 } else { 50 };
    let allowed = 1 <= requested <= 200
        && (cursor_length is None || 1 <= cursor_length->Some_0 <= 4096);
    match result {
        Some(value) => allowed && value == requested,
        None => !allowed,
    }
}

pub open spec fn allocation_metric_rule(metric: Metric, allocation: AllocationMetric) -> bool {
    &&& (allocation.index == 0 <==> metric is Cpu)
    &&& (allocation.index == 1 <==> metric is Memory)
    &&& (allocation.index == 2 <==> metric is Disk)
    &&& (metric is Cpu ==> allocation.field@ == "cpu_core_hours"@ && allocation.unit@ == "core-hours"@)
    &&& (metric is Memory ==> allocation.field@ == "memory_gib_hours"@ && allocation.unit@ == "GiB-hours"@)
    &&& (metric is Disk ==> allocation.field@ == "disk_gib_hours"@ && allocation.unit@ == "GiB-hours"@)
}

pub open spec fn allocation_member_rule(expected: &str, actual: Option<&str>, accepted: bool) -> bool {
    accepted <==> (actual matches Some(actual) && actual@ == expected@)
}

pub open spec fn allocation_size_rule(count: usize, reported: i64, valid: bool) -> bool {
    valid <==> reported == count as i64
}

pub open spec fn allocation_page_length_rule(start: usize, end: usize, actual: usize, valid: bool) -> bool {
    valid <==> start as int + actual as int == end as int
}

pub open spec fn allocation_cursor_amount_rule(cursor: Option<u64>, committed: u64, valid: bool) -> bool {
    valid <==> (cursor matches Some(value) && value == committed)
}

pub open spec fn allocation_rank_at_rule(start: usize, offset: usize, result: Option<usize>) -> bool {
    match result {
        Some(index) => index as int == start as int + offset as int,
        None => start as int + offset as int > usize::MAX,
    }
}
}
