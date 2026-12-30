#![feature(proc_macro_hygiene)]

#[path = "../../src/decisions.rs"]
mod rules;

use rules::*;
use vstd::prelude::*;

verus! {

pub fn check_fixture_selection(candidate: &[u8], selected: &[u8]) {
    let matches = fixture_matches(candidate, selected);
    assert(matches ==> candidate@ =~= selected@);
    let fixture: &[u8] = &[b'a', b'b'];
    let other: &[u8] = &[b'a', b'c'];
    let exact = fixture_matches(fixture, fixture);
    let different = fixture_matches(fixture, other);
    assert(exact && !different);
}

pub(crate) fn check_serving_identity(identity: ServingIdentity) {
    let accepted = serving_identity_matches(identity);
    assert(accepted ==> identity.process && identity.nonce && identity.body);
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

pub fn check_slot_reservation(since: Option<i64>, last: Option<i64>, slot: i64, now: i64) {
    let claim = slot_claimable(since, last, slot, now);
    assert(claim ==> slot <= now && since is Some);
    let first = slot_claimable(Some(10), None, 10, 10);
    let repeated = slot_claimable(Some(10), Some(10), 10, 11);
    let future = slot_claimable(Some(10), Some(10), 12, 11);
    let disabled = slot_claimable(None, None, 10, 11);
    assert(first && !repeated && !future && !disabled);
}

pub fn check_funding_window(count: i64, cost: i64, attempts: u32, cap: u32, charge: u32) {
    let fits = funding_window_allows(count, cost, attempts, cap, charge);
    assert(fits ==> cost as int + charge as int <= cap as int);
    let last_credit = funding_window_allows(1, 4, 2, 9, 5);
    let last_attempt = funding_window_allows(2, 4, 2, 9, 5);
    let insufficient = funding_window_allows(1, 4, 2, 8, 5);
    assert(last_credit && !last_attempt && !insufficient);
}

pub fn check_receipt_preflight(matching: bool, original: u16, observed: u16) {
    let result = receipt_preflight(matching, original, observed);
    assert(result is ReadBody ==> matching && 200 <= original <= 202 && 200 <= observed <= 202);
    let mismatch = receipt_preflight(false, 200, 500);
    let bad_status = receipt_preflight(true, 202, 203);
    let ok = receipt_preflight(true, 202, 200);
    assert(mismatch is OriginalSubmissionMismatch && bad_status is HttpStatusMismatch && ok is ReadBody);
}

} // verus!
