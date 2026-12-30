verus! {
pub open spec fn title_discovery_allowed_rule(querying: bool, queue_empty: bool, inflight: usize, capacity: usize, result: bool) -> bool {
    !result <==> (querying || !queue_empty || inflight >= capacity)
}

pub open spec fn title_start_allowed_rule(inflight: usize, capacity: usize, due: bool, result: bool) -> bool {
    !result <==> (!due || inflight >= capacity)
}

pub open spec fn title_queue_prefix_rule(rows: usize, result: usize) -> bool {
    result <= rows && result <= 20 && (result == rows || result == 20)
}
}
