verus! {

pub open spec fn lane_scope_rule(expected: &str, stored: Option<&str>, accepted: bool) -> bool {
    accepted == (stored matches Some(id) && id@ == expected@)
}

pub open spec fn invalid_lane_counters_rule(
    order: StoredValue<i64>, fence: StoredValue<i64>, result: Result<bool, ()>,
) -> bool {
    let malformed = order is Malformed || fence is Malformed;
    let nonpositive = (order matches StoredValue::Present(value) && value <= 0)
        || (fence matches StoredValue::Present(value) && value <= 0);
    (malformed && result == Err(())) || (!malformed && result == Ok(nonpositive))
}

pub open spec fn lane_counters_rule(
    order: i64, fence: StoredLaneFence, result: Option<(u64, u64)>,
) -> bool {
    if order <= 0 {
        result is None
    } else {
        match fence {
            StoredLaneFence::Missing => result == Some((order as u64, 1)),
            StoredLaneFence::Signed(next) => if next > 0 {
                result == Some((order as u64, next as u64))
            } else {
                result is None
            },
            StoredLaneFence::Invalid => result is None,
        }
    }
}

pub open spec fn lease_identity_matches(
    expected_agent: &str, stored_agent: &str, fence: u64, next_fence: u64,
) -> bool {
    &&& expected_agent@ == stored_agent@
    &&& 0 < fence < next_fence
}

#[verifier::prophetic]
pub open spec fn lane_lease_expiry_single_answer<F: FnOnce() -> bool>(
    expected_agent: &str, stored_agent: &str, fence: u64, next_fence: u64, expiry: F,
) -> bool {
    lease_identity_matches(expected_agent, stored_agent, fence, next_fence)
        ==> (expiry.requires(()) && (expiry.ensures((), true) != expiry.ensures((), false)))
}

#[verifier::prophetic]
pub open spec fn lane_lease_custody_rule<F: FnOnce() -> bool>(
    expected_agent: &str, stored_agent: &str, fence: u64, next_fence: u64, read_expiry: F, accepted: bool,
) -> bool {
    if lease_identity_matches(expected_agent, stored_agent, fence, next_fence) {
        read_expiry.ensures((), accepted)
    } else {
        !accepted
    }
}

}
