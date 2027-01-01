use crate::store::runtime_activity::order::strict_byte_order;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn work_lease_grant_rule(parsed: Option<u64>, millis: i64, result: Option<u64>) -> bool {
    if parsed is Some && 1 <= millis <= 15_000 {
        result == Some(millis as u64)
    } else {
        result is None
    }
}

pub open spec fn work_lease_remaining_rule(until: Option<u64>, now: Option<u64>, result: Option<i64>) -> bool {
    let difference = 1000 * (until->0 as int - now->0 as int);
    if until is Some && now is Some && 0 <= difference <= i64::MAX {
        result == Some(difference as i64)
    } else {
        result is None
    }
}

pub open spec fn work_lease_protocol_rule<P>(
    renewable: bool,
    before: Option<P>,
    after: Option<P>,
    renewed: P,
    selected: bool,
) -> bool {
    &&& selected == (renewable || before is Some)
    &&& after == if selected { Some(renewed) } else { before }
}

#[verifier::prophetic]
pub open spec fn work_lease_clock_observation_defined<F: FnOnce() -> Option<u64>>(
    now: &[u8], requested_until: &[u8], parsed_request: Option<u64>, parse_now: F,
) -> bool {
    parsed_request is Some && strict_byte_order(now@, requested_until@) ==> {
        &&& parse_now.requires(())
        &&& exists|value: Option<u64>| #[trigger] parse_now.ensures((), value)
        &&& forall|left: Option<u64>, right: Option<u64>|
            #[trigger] parse_now.ensures((), left) && #[trigger] parse_now.ensures((), right)
                ==> left == right
    }
}

#[verifier::prophetic]
pub open spec fn work_lease_renewal_second_rule<F: FnOnce() -> Option<u64>>(
    now: &[u8],
    requested_until: &[u8],
    parsed_request: Option<u64>,
    parse_now: F,
    result: Option<u64>,
) -> bool {
    if parsed_request is Some && strict_byte_order(now@, requested_until@) {
        exists |parsed: Option<u64>| #[trigger] parse_now.ensures((), parsed)
            && result == if parsed is Some && parsed->0 as int + 15 <= u64::MAX {
                Some((parsed->0 as int + 15) as u64)
            } else {
                None
            }
    } else {
        result is None
    }
}

pub open spec fn work_lease_expiry_rule(cap: &str, requested: &str, result: bool) -> bool {
    result == strict_byte_order(requested.spec_bytes(), cap.spec_bytes())
}

} // verus!
