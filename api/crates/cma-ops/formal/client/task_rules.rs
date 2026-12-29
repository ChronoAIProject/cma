#![feature(proc_macro_hygiene)]

#[path = "../../src/decisions.rs"]
mod rules;

use rules::*;
use vstd::prelude::*;

verus! {

pub fn check_scan_pages() {
    let last = scan_can_continue(4095);
    let exhausted = scan_can_continue(4096);
    assert(last && !exhausted);
}

pub fn check_page_size() {
    let last = page_size_allowed(20);
    let oversized = page_size_allowed(21);
    assert(last && !oversized);
}

pub fn check_continuation() {
    let fresh = continuation_allowed(4096, false, false);
    let replayed = continuation_allowed(500, false, true);
    let control = continuation_allowed(500, true, false);
    let empty = continuation_allowed(0, false, false);
    assert(fresh && !replayed && !control && !empty);
}

pub fn check_effect_budget() {
    let exact = lease_covers_effect(Some(25_000_000_000), 25_000_000_000);
    let plus_one = lease_covers_effect(Some(25_000_000_001), 25_000_000_000);
    let expired = lease_covers_effect(None, 25_000_000_000);
    assert(!exact && plus_one && !expired);
}

} // verus!
