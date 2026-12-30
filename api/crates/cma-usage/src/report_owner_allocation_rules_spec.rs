use vstd::string::StringSliceAdditionalSpecFns;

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
    let row_matches = row_owner matches Some(row) && row.spec_bytes() == owner.spec_bytes();
    let source_matches = source_owner matches Some(source) && source.spec_bytes() == owner.spec_bytes();
    accepted <==> row_matches && source_matches && rank == Some(expected_rank as i64)
}

}
