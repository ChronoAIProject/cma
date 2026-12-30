#![feature(proc_macro_hygiene)]

#[path = "../../src/evidence_rules.rs"]
mod rules;

use rules::*;
use vstd::prelude::*;

verus! {

pub fn check_safe_positive(value: u64) {
    let safe = safe_positive(value);
    assert(safe ==> 0 < value <= 9_007_199_254_740_991);
    let maximum = safe_positive(9_007_199_254_740_991);
    let after = safe_positive(9_007_199_254_740_992);
    let zero = safe_positive(0);
    assert(maximum && !after && !zero);
}

pub fn check_receipt_size(bytes: usize) {
    let allowed = receipt_size_allowed(bytes);
    assert(allowed ==> bytes <= 8192);
    let last = receipt_size_allowed(8192);
    let after = receipt_size_allowed(8193);
    assert(last && !after);
}

pub fn check_clock_bounds(utc: u128, uncertainty: u128)
    requires utc as int + uncertainty as int <= u128::MAX,
{
    let interval = clock_bounds(utc, uncertainty);
    assert(interval.0 <= utc <= interval.1);
    let at_epoch = clock_bounds(5, 8);
    let ordinary = clock_bounds(12, 3);
    assert(at_epoch == (0u128, 13u128) && ordinary == (9u128, 15u128));
}

pub(crate) fn check_receipt_priority(candidate: ReceiptChecks) {
    let decision = receipt_decision(candidate);
    assert(!(decision is Accepted) || candidate.valid);
    let checks = ReceiptChecks {
        valid: true, candidate: true, scope: false, source_and_clock: true,
        kind: true, authority: true, artifact: false,
    };
    let refused = receipt_decision(checks);
    assert(refused is Scope);
    let accepted = receipt_decision(ReceiptChecks {
        valid: true, candidate: true, scope: true, source_and_clock: true,
        kind: true, authority: true, artifact: true,
    });
    assert(accepted is Accepted);
}

pub fn check_window(earliest: u128, latest: u128, opened: u128, now: u128) {
    let decision = window_decision(earliest, latest, opened, now);
    assert(decision is Contained ==> opened <= earliest && latest <= now);
    let lo = window_decision(20, 22, 20, 22);
    let overlap = window_decision(19, 21, 20, 22);
    let outside = window_decision(10, 11, 20, 22);
    assert(lo is Contained && overlap is Ambiguous && outside is Outside);
}

pub fn check_order(left: (u128, u128), right: (u128, u128)) {
    let order = clock_order(left, right, None);
    assert(order is Before ==> left.1 < right.0);
    let mono = clock_order((10, 20), (100, 120), Some((8, 3)));
    let touching = clock_order((10, 20), (20, 40), None);
    let overlap = clock_order((10, 20), (15, 25), None);
    assert(mono is After && touching is Equal && overlap is Ambiguous);
}

pub fn check_renewal_time(earliest: u128, latest: u128, lease_end: u128) {
    let result = renewal_time_decision(earliest, latest, lease_end);
    assert(result is Contained ==> latest < lease_end);
    let elapsed = renewal_time_decision(20, 30, 20);
    let touches = renewal_time_decision(20, 30, 30);
    let after = renewal_time_decision(20, 30, 31);
    assert(elapsed is Outside && touches is Ambiguous && after is Contained);
}

pub(crate) fn check_fault_time(
    begin: (u128, u128), end: (u128, u128), left: ClockOrder, right: ClockOrder,
    opened: u128, now: u128,
) {
    let result = fault_time_decision(begin, end, left, right, opened, now);
    assert(result is Contained ==> begin.0 >= opened && end.1 <= now);
    let good = fault_time_decision((10, 10), (40, 40), ClockOrder::Equal, ClockOrder::Before, 10, 40);
    let outside = fault_time_decision((10, 10), (41, 41), ClockOrder::Before, ClockOrder::Ambiguous, 10, 40);
    let unclear = fault_time_decision((10, 10), (40, 40), ClockOrder::Ambiguous, ClockOrder::Before, 10, 40);
    assert(good is Contained && outside is Outside && unclear is Ambiguous);
}

pub fn check_opaque_identifier(bytes: &[u8]) {
    let allowed = opaque_id_allowed(bytes);
    assert(allowed ==> 1 <= bytes@.len() <= 128);
    let good = [b'z'];
    let bad_head = [b'-', b'z'];
    let bad_suffix = [b'z', b' '];
    let exact = opaque_id_allowed(&good);
    let invalid_head = opaque_id_allowed(&bad_head);
    let invalid_suffix = opaque_id_allowed(&bad_suffix);
    let empty = opaque_id_allowed(&[]);
    assert(good@.len() == 1);
    assert(bad_suffix@[1] == b' ');
    assert(exact && !invalid_head && !invalid_suffix && !empty);
}

pub fn check_ascii_alphanumeric(byte: u8) {
    let allowed = ascii_alphanumeric(byte);
    assert(allowed ==> byte < 128);
    let digit = ascii_alphanumeric(b'0');
    let letter = ascii_alphanumeric(b'Z');
    let punctuation = ascii_alphanumeric(b':');
    assert(digit && letter && !punctuation);
}

pub fn check_timestamp_bound(value: u128) {
    let allowed = timestamp_ns_allowed(value);
    assert(allowed ==> value < 1_000_000_000_000_000_000_000_000_000_000);
    let last = timestamp_ns_allowed(999_999_999_999_999_999_999_999_999_999);
    let too_large = timestamp_ns_allowed(1_000_000_000_000_000_000_000_000_000_000);
    assert(last && !too_large);
}

} // verus!
