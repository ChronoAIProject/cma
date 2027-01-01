verus! {

pub open spec fn live_skill_retry_rule(
    known_conflict: bool,
    attempt: usize,
    attempts: usize,
    result: bool,
) -> bool {
    result <==> known_conflict && attempt as int + 1 < attempts
}

pub open spec fn live_skill_clock_rule(order: std::cmp::Ordering, result: bool) -> bool {
    result <==> !(order is Greater)
}

}
