use super::WORK_LEASE_SECONDS;
use crate::store::runtime_activity::activity_ids_ordered;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures work_lease_grant_rule(parsed_expiry, millis, result)))]
pub fn work_lease_grant_millis(parsed_expiry: Option<u64>, millis: i64) -> Option<u64> {
    if parsed_expiry.is_none() || millis < 1 || millis > WORK_LEASE_SECONDS as i64 * 1000 {
        return None;
    }
    Some(millis as u64)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures work_lease_remaining_rule(until, now, result)))]
pub fn checked_work_lease_remaining(until: Option<u64>, now: Option<u64>) -> Option<i64> {
    let (Some(until), Some(now)) = (until, now) else {
        return None;
    };
    let seconds = until.checked_sub(now)?;
    if seconds > (i64::MAX / 1000) as u64 {
        return None;
    }
    Some(seconds as i64 * 1000)
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures work_lease_protocol_rule(renewable, *old(protocol), *final(protocol), renewed, selected),
))]
pub fn select_renewed_work_authority<P: Copy>(
    renewable: bool,
    protocol: &mut Option<P>,
    renewed: P,
) -> bool {
    if renewable || protocol.is_some() {
        *protocol = Some(renewed);
        true
    } else {
        false
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires work_lease_clock_observation_defined(now, requested_until, parsed_request, parse_now),
    ensures work_lease_renewal_second_rule(now, requested_until, parsed_request, parse_now, result),
))]
pub fn checked_work_renewal_second(
    now: &[u8],
    requested_until: &[u8],
    parsed_request: Option<u64>,
    parse_now: impl FnOnce() -> Option<u64>,
) -> Option<u64> {
    if parsed_request.is_none() || !activity_ids_ordered(now, requested_until) {
        return None;
    }
    let parsed_now = parse_now();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(parse_now.ensures((), parsed_now));
    }
    parsed_now?.checked_add(WORK_LEASE_SECONDS)
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures work_lease_expiry_rule(cap, requested, result)))]
pub fn work_renewal_uses_request(cap: &str, requested: &str) -> bool {
    activity_ids_ordered(requested.as_bytes(), cap.as_bytes())
}
