#![feature(proc_macro_hygiene)]

#[path = "../../src/decisions.rs"]
mod rules;

use rules::*;
use vstd::prelude::*;

verus! {

pub fn check_fixture_selection() {
    let fixture: &[u8] = &[b'a', b'b'];
    let other: &[u8] = &[b'a', b'c'];
    let exact = fixture_matches(fixture, fixture);
    let different = fixture_matches(fixture, other);
    assert(exact && !different);
}

pub fn check_serving_identity() {
    let wrong_process = serving_identity_matches(ServingIdentity {
        run: true, lane: true, candidate: true, origin: true, replica: true,
        process: false, nonce: true, method: true, path: true, status: true, body: true,
    });
    let exact = serving_identity_matches(ServingIdentity {
        run: true, lane: true, candidate: true, origin: true, replica: true,
        process: true, nonce: true, method: true, path: true, status: true, body: true,
    });
    assert(!wrong_process && exact);
}

pub fn check_slot_reservation() {
    let first = slot_claimable(Some(10), None, 10, 10);
    let repeated = slot_claimable(Some(10), Some(10), 10, 11);
    let future = slot_claimable(Some(10), Some(10), 12, 11);
    let disabled = slot_claimable(None, None, 10, 11);
    assert(first && !repeated && !future && !disabled);
}

pub fn check_funding_window() {
    let last_credit = funding_window_allows(1, 4, 2, 9, 5);
    let last_attempt = funding_window_allows(2, 4, 2, 9, 5);
    let insufficient = funding_window_allows(1, 4, 2, 8, 5);
    assert(last_credit && !last_attempt && !insufficient);
}

} // verus!
