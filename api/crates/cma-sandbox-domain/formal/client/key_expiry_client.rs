use cma_sandbox_domain::key_expiry::key_expired_for_retirement;

verus! {

pub fn check_key_expiry_boundaries() {
    let expiry = Some(100_000i64);
    let missing = key_expired_for_retirement(None, 90_000, 4_000_000);
    let future = key_expired_for_retirement(expiry, 90_000, 99_999);
    let recent = key_expired_for_retirement(expiry, 90_000, 3_999_999);
    let backwards = key_expired_for_retirement(expiry, 4_000_001, 4_000_000);
    let exact = key_expired_for_retirement(expiry, 90_000, 4_000_000);
    let later = key_expired_for_retirement(expiry, 4_000_000, 4_000_001);
    let equal_clock = key_expired_for_retirement(expiry, 4_000_000, 4_000_000);
    let overflow = key_expired_for_retirement(Some(i64::MAX - 1), 90_000, i64::MAX);
    assert(!missing);
    assert(!future);
    assert(!recent);
    assert(!backwards);
    assert(exact); // checks key_expiry_rule with check_key_expiry_boundaries in retirement_key_expiry_boundaries
    assert(later);
    assert(equal_clock);
    assert(!overflow);
}

pub fn check_key_expiry_all_inputs(expiry: Option<i64>, observed: i64, now: i64) {
    let ended = key_expired_for_retirement(expiry, observed, now);
    assert(expiry.is_none() || now < observed ==> !ended);
    if let Some(expiry) = expiry {
        assert(ended ==> now as int - expiry as int >= 3_900_000);
        assert(now >= observed && now as int - expiry as int >= 3_900_000 ==> ended);
    }
}

} // verus!
