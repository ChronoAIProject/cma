use cma_sandbox_domain::store::work_lease::rules::*;
use vstd::prelude::*;

verus! {

pub fn check_work_lease_grant() {
    let first = work_lease_grant_millis(Some(0), 1);
    let last = work_lease_grant_millis(Some(1), 15_000);
    let exceeded = work_lease_grant_millis(Some(1), 15_001);
    assert(first == Some(1) && last == Some(15_000) && exceeded is None); // checks work_lease_grant_rule with work_lease_client::check_work_lease_grant in store_cases::work_lease_grants_use_exact_remaining_authority
}

pub fn check_work_lease_remaining() {
    let later = checked_work_lease_remaining(Some(38), Some(23));
    let already_ended = checked_work_lease_remaining(Some(22), Some(23));
    let too_far = checked_work_lease_remaining(Some(u64::MAX), Some(0));
    assert(later == Some(15_000) && already_ended is None && too_far is None); // checks work_lease_remaining_rule with work_lease_client::check_work_lease_remaining in store_cases::work_lease_grants_use_exact_remaining_authority
}

pub fn check_work_lease_protocol() {
    let mut protocol = None;
    let legacy = select_renewed_work_authority(false, &mut protocol, 1u8);
    let before = protocol;
    let opt_in = select_renewed_work_authority(true, &mut protocol, 1u8);
    let retained = select_renewed_work_authority(false, &mut protocol, 1u8);
    assert(!legacy && before is None && opt_in && retained && protocol == Some(1)); // checks work_lease_protocol_rule with work_lease_client::check_work_lease_protocol in store_cases::work_renewal_keeps_retained_protocol_after_deadline_refusal
}

pub fn check_work_lease_renewal_second() {
    let empty: &[u8] = &[];
    let later: &[u8] = &[b'z'];
    let parse = || -> (parsed: Option<u64>) ensures parsed == Some(10) { Some(10) };
    assert(parse.ensures((), Some(10)));
    let valid = checked_work_renewal_second(
        empty, later, Some(1), parse,
    );
    let equal = checked_work_renewal_second(
        later, later, Some(1), || -> (parsed: Option<u64>) ensures parsed == Some(10) { Some(10) },
    );
    assert(valid == Some(25) && equal is None); // checks work_lease_renewal_second_rule with work_lease_client::check_work_lease_renewal_second in store_cases::work_renewal_keeps_retained_protocol_after_deadline_refusal
}

pub fn check_work_lease_expiry() {
    let cap = "2026-01-01T00:00:15Z";
    let same = work_renewal_uses_request(cap, cap);
    assert(!same); // checks work_lease_expiry_rule with work_lease_client::check_work_lease_expiry in store_cases::work_renewal_keeps_retained_protocol_after_deadline_refusal
}

} // verus!
