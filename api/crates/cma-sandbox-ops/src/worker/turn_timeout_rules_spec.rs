verus! {
pub open spec fn turn_timeout_candidate_rule<T>(
    observed: Option<(&T, bool, i64)>, deadline: i64, result: Option<&T>,
) -> bool {
    match result {
        Some(policy) => observed == Some((policy, true, deadline)),
        None => observed.is_none() || !observed.unwrap().1 || observed.unwrap().2 != deadline,
    }
}

pub open spec fn turn_timeout_page_complete_rule(rows: usize, limit: usize, result: bool) -> bool {
    !result <==> limit <= rows
}

pub open spec fn turn_timeout_overdue_ms_rule(now: i64, deadline: i64, result: i64) -> bool {
    let elapsed = now as int - deadline as int;
    &&& (result == 0 <==> elapsed <= 0)
    &&& (result == i64::MAX <==> elapsed >= i64::MAX as int)
    &&& (0 < elapsed < i64::MAX as int ==> result as int == elapsed)
}
}
