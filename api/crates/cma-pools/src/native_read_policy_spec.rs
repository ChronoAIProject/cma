verus! {

pub open spec fn non_retired_pool_status_rule(result: [&str; 4]) -> bool {
    &&& result@[0]@ == "preparing"@
    &&& result@[1]@ == "active"@
    &&& result@[2]@ == "draining"@
    &&& result@[3]@ == "removing"@
}

pub open spec fn target_scan_yield_rule(decoded: usize, result: bool) -> bool {
    result <==> decoded % 4 == 0
}

}
