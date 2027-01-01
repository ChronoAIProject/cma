verus! {

pub open spec fn network_policy_byte_count_rule(bytes: usize, result: bool) -> bool {
    result <==> bytes <= 65_536
}

pub open spec fn network_policy_list_counts_rule(first: usize, second: usize, result: bool) -> bool {
    result <==> first <= 64 && second <= 64
}

pub open spec fn network_policy_port_range_rule(begin: Option<i32>, end: Option<i32>, result: bool) -> bool {
    result <==> (match begin { None => end is None, Some(port) =>
        1 <= port <= 65_535 && (match end { None => true, Some(last) => port <= last <= 65_535 }) })
}

}
