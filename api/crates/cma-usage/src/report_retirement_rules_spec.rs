verus! {

pub open spec fn report_retired_state_rule(kind: SnapshotKind, state: &str) -> bool {
    &&& (kind is Retained ==> state@ == "view_retired"@)
    &&& (!(kind is Retained) ==> state@ == "retired"@)
}

pub open spec fn report_sweep_order_rule(projected: bool, order: [Option<ChildFamily>; 4]) -> bool {
    &&& order@[0] == Some(ChildFamily::Rows)
    &&& order@[1] == Some(ChildFamily::Charts)
    &&& (projected ==> (order@[2] == Some(ChildFamily::Derived) && order@[3] == Some(ChildFamily::Contributors)))
    &&& (!projected ==> (order@[2].is_none() && order@[3].is_none()))
}

pub open spec fn report_sweep_batch_rule(fetched: usize, available: u8, batch: SweepBatch) -> bool {
    &&& batch.count <= fetched && batch.count <= available
    &&& (batch.count == fetched || batch.count == available)
    &&& batch.remaining as int + batch.count as int == available
    &&& (batch.exhausted <==> batch.count == fetched)
}

pub open spec fn report_sweep_receipt_rule(write_errors: bool, concern_error: bool, count: Option<i64>, expected: i64, accepted: bool) -> bool {
    accepted <==> !write_errors && !concern_error && (count matches Some(actual) && actual == expected)
}

pub open spec fn report_retirement_fenced_rule(matched: u64, accepted: bool) -> bool {
    accepted <==> matched == 1
}


pub open spec fn report_sweep_limit_rule(remaining: u8, result: i64) -> bool {
    result as int == remaining as int + 1
}

pub open spec fn report_cleanup_deadline_rule(at: u64, result: Option<u64>) -> bool {
    match result {
        Some(cutoff) => cutoff as int == at as int + 60,
        None => at as int + 60 > u64::MAX,
    }
}
}
