verus! {

pub open spec fn signed_count_value(count: u64) -> Option<i64> {
    if count <= i64::MAX { Some(count as i64) } else { None }
}

pub open spec fn signed_count_rule(count: u64, result: Option<i64>) -> bool {
    result == signed_count_value(count)
}

pub open spec fn view_finish_counts_rule(
    expected: u64, rows: u64, charts: u64, stored_rows: Option<i64>,
    stored_charts: Option<i64>, accepted: bool,
) -> bool {
    let chart_floor = if (rows as int) * 3 > u64::MAX { u64::MAX as int } else { rows as int * 3 };
    accepted <==> rows == expected
        && stored_rows == signed_count_value(rows)
        && stored_charts == signed_count_value(charts)
        && charts >= chart_floor
}

pub open spec fn view_finish_lifetime_rule(expires: u64, leased: u64, at: u64, accepted: bool) -> bool {
    accepted <==> expires == leased && at < leased
}

pub open spec fn view_finish_rule(
    key: &str, revision: i64, report: &str, generation: i64,
    at: u64, expiry: u64, success: bool, result: &ViewFinish<'_>,
) -> bool {
    &&& result.key@ == key@
    &&& result.revision == revision
    &&& result.report@ == report@
    &&& result.generation == generation
    &&& result.generated_at == at as i64
    &&& result.expiry == expiry as i64
    &&& result.publish_latest == success
    &&& (success ==> (result.state@ == "view_ready"@ && result.retire_after == expiry as i64))
    &&& (!success ==> (result.state@ == "view_failed"@ && result.retire_after == at as i64))
}

pub open spec fn view_finish_ack_rule(matched: u64, accepted: bool) -> bool {
    accepted <==> matched == 1
}

pub open spec fn view_previous_retirement_rule(at: u64, result: Option<u64>) -> bool {
    match result {
        Some(deadline) => deadline as int == at as int + 30,
        None => at as int + 30 > u64::MAX,
    }
}
}
