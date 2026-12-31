verus! {
pub open spec fn turn_timeout_candidate_rule<T>(
    observed: Option<(&T, bool, i64)>, deadline: i64, result: Option<&T>,
) -> bool {
    match result {
        Some(policy) => observed == Some((policy, true, deadline)),
        None => observed.is_none() || !observed.unwrap().1 || observed.unwrap().2 != deadline,
    }
}
}
