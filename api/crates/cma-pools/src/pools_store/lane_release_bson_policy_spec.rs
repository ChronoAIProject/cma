verus! {

pub open spec fn pool_lane_label_rule(label: &str, result: Option<WarmPoolLane>) -> bool {
    &&& (result == Some(WarmPoolLane::Agent)) <==> label@ == "agent"@
    &&& (result == Some(WarmPoolLane::Machine)) <==> label@ == "machine"@
    &&& (result is None) <==> (label@ != "agent"@ && label@ != "machine"@)
}

pub open spec fn stored_pool_lane_is_active_rule(label: &str, result: bool) -> bool {
    result <==> label@ == "active"@
}

pub open spec fn pool_lane_count_rule(stored: i64, maximum: u32, result: Option<u32>) -> bool {
    &&& (result is Some) <==> 0 <= stored as int <= maximum as int
    &&& (result matches Some(count) ==> count as int == stored as int)
}

}
