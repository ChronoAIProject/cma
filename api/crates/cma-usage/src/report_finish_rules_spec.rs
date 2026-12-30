verus! {

pub open spec fn signed_count_matches(actual: u64, stored: Option<i64>) -> bool {
    match stored {
        None => actual > i64::MAX,
        Some(stored) => stored as int == actual as int,
    }
}

pub open spec fn report_finish_counts_rule(expected: u64, rows: u64, charts: u64, stored_rows: Option<i64>, stored_charts: Option<i64>, accepted: bool) -> bool {
    let chart_count_complete = (charts as int) >= 3 * (rows as int) || charts == u64::MAX;
    accepted <==> expected == rows && chart_count_complete
        && signed_count_matches(rows, stored_rows) && signed_count_matches(charts, stored_charts)
}

pub open spec fn report_finish_lifetime_rule(expires: u64, leased_expires: u64, now: u64, accepted: bool) -> bool {
    !accepted <==> expires <= now || expires != leased_expires
}

pub open spec fn report_finish_plan_rule(retention: Option<(u64, u64)>, success: bool, plan: ReportFinish) -> bool {
    &&& plan.complete == success
    &&& (plan.publish_pointer <==> retention.is_some() && success)
    &&& match retention {
        Some((expires, generated_at)) => {
            &&& (success ==> (plan.state@ == "view_ready"@ && plan.retired_at == Some(expires)))
            &&& (!success ==> (plan.state@ == "view_failed"@ && plan.retired_at == Some(generated_at)))
        },
        None => {
            &&& plan.retired_at.is_none()
            &&& (success ==> plan.state@ == "ready"@)
            &&& (!success ==> plan.state@ == "failed"@)
        },
    }
}

}
