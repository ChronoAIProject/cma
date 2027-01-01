verus! {

pub open spec fn open_capacity_budget_rule(
    sessions: usize,
    session_reserve: usize,
    requests: usize,
    request_reserve: usize,
    result: (usize, usize),
) -> bool {
    &&& result.0 as int == if sessions > session_reserve { sessions as int - session_reserve as int } else { 0 }
    &&& result.1 as int == if requests > request_reserve { requests as int - request_reserve as int } else { 0 }
}

pub open spec fn open_positive_count_rule(count: usize, result: bool) -> bool {
    result <==> count > 0
}

}
