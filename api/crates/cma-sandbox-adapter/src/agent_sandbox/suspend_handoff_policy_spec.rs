verus! {

pub open spec fn suspend_handoff_is_fresh_rule(elapsed_ns: u128, result: bool) -> bool {
    result == (elapsed_ns < 5_000_000_000)
}

pub open spec fn suspend_handoff_cache_should_prune_rule(entries: usize, result: bool) -> bool {
    result == (entries >= 256)
}

}
