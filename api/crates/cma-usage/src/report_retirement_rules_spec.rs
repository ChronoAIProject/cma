verus! {

pub open spec fn report_retired_state_rule(view: bool, state: &str) -> bool {
    &&& (view ==> state@ == "view_retired"@)
    &&& (!view ==> state@ == "retired"@)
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

}
