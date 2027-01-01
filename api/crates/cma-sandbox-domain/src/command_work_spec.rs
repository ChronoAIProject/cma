verus! {

pub open spec fn command_lease_live_rule(now: Option<u64>, until: Option<u64>, live: bool) -> bool {
    live == match (now, until) {
        (Some(now), Some(until)) => now < until,
        _ => false,
    }
}

} // verus!
