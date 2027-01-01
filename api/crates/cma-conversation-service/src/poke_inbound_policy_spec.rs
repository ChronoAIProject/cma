verus! {

pub open spec fn poke_target_rule(expected: &str, target: Option<&str>, allowed: bool) -> bool {
    allowed <==> (target matches Some(actual) && actual@ == expected@)
}

pub open spec fn poke_peer_rule(local: &str, sender: &str, receiver: &str, allowed: bool) -> bool {
    allowed <==> (sender@ != local@ && receiver@ == local@)
}

pub open spec fn poke_bucket_rule(bucket: u16, count: u16, valid: bool) -> bool {
    valid <==> bucket < count
}

pub open spec fn poke_refresh_rule<T>(
    ready: bool,
    refreshed: &Option<T>,
    current: bool,
    outcome: &Result<T, RefreshRefusal>,
) -> bool {
    match outcome {
        Ok(view) => ready && refreshed == &Some(*view),
        Err(RefreshRefusal::Unavailable) => !ready || (refreshed is None && !current),
        Err(RefreshRefusal::Unconfirmed) => ready && refreshed is None && current,
    }
}

}
