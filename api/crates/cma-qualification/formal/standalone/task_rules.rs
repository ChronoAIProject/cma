#![feature(proc_macro_hygiene)]

#[path = "../../src/evidence_rules.rs"]
mod rules;

use rules::*;
use vstd::prelude::*;

verus! {

pub fn check_safe_positive() {
    let maximum = safe_positive(9_007_199_254_740_991);
    let after = safe_positive(9_007_199_254_740_992);
    let zero = safe_positive(0);
    assert(maximum && !after && !zero);
}

pub fn check_receipt_size() {
    let last = receipt_size_allowed(8192);
    let after = receipt_size_allowed(8193);
    assert(last && !after);
}

pub fn check_clock_bounds() {
    let at_epoch = clock_bounds(5, 8);
    let ordinary = clock_bounds(12, 3);
    assert(at_epoch == (0u128, 13u128) && ordinary == (9u128, 15u128));
}

pub fn check_receipt_priority() {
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

pub fn check_window() {
    let lo = window_decision(20, 22, 20, 22);
    let overlap = window_decision(19, 21, 20, 22);
    let outside = window_decision(10, 11, 20, 22);
    assert(lo is Contained && overlap is Ambiguous && outside is Outside);
}

pub fn check_order() {
    let mono = clock_order((10, 20), (100, 120), Some((8, 3)));
    let touching = clock_order((10, 20), (20, 40), None);
    let overlap = clock_order((10, 20), (15, 25), None);
    assert(mono is After && touching is Equal && overlap is Ambiguous);
}

} // verus!
