verus! {

pub open spec fn retry_start_rule(transient: bool, attempt: usize, limit: usize, retry: bool) -> bool {
    retry <==> transient && attempt < limit
}

pub open spec fn teardown_revision_rule(expected: u64, stored: i64, current: u64, valid: bool) -> bool {
    valid <==> 0 <= stored && stored as int == expected as int + 1 && stored as int <= current as int
}

} // verus!
