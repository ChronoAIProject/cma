verus! {

pub open spec fn event_page_limit_result(requested: u16, maximum: u16, accepted: bool) -> bool {
    accepted == (1 <= requested <= maximum)
}

pub open spec fn event_page_count_result(head: u64, after: u64, limit: u16, result: Option<u64>) -> bool {
    &&& (result is None) == (head < after)
    &&& result is Some ==> {
        let count = result->0 as int;
        let remaining = head as int - after as int;
        &&& count <= limit as int
        &&& count <= remaining
        &&& (count == limit as int || count == remaining)
    }
}
}
