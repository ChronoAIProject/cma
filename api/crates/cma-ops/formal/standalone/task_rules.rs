#![feature(proc_macro_hygiene)]

#[path = "../../src/decisions.rs"]
mod rules;

use rules::*;
use vstd::prelude::*;

verus! {

pub fn check_scan_pages(pages: usize) {
    let can_continue = scan_can_continue(pages);
    assert(can_continue ==> pages < 4096);
    let last = scan_can_continue(4095);
    let exhausted = scan_can_continue(4096);
    assert(last && !exhausted);
}

pub fn check_page_size(count: usize) {
    let allowed = page_size_allowed(count);
    assert(allowed ==> count <= 20);
    let last = page_size_allowed(20);
    let oversized = page_size_allowed(21);
    assert(last && !oversized);
}

pub fn check_continuation(bytes: usize, control: bool, replayed: bool) {
    let allowed = continuation_allowed(bytes, control, replayed);
    assert(allowed ==> !replayed && !control);
    let fresh = continuation_allowed(4096, false, false);
    let replayed = continuation_allowed(500, false, true);
    let control = continuation_allowed(500, true, false);
    let empty = continuation_allowed(0, false, false);
    assert(fresh && !replayed && !control && !empty);
}

pub fn check_effect_budget(remaining: Option<u128>, budget: u128) {
    let allowed = lease_covers_effect(remaining, budget);
    assert(allowed ==> remaining is Some);
    if let Some(available) = remaining {
        assert(allowed ==> available > budget);
    }
    let exact = lease_covers_effect(Some(25_000_000_000), 25_000_000_000);
    let plus_one = lease_covers_effect(Some(25_000_000_001), 25_000_000_000);
    let expired = lease_covers_effect(None, 25_000_000_000);
    assert(!exact && plus_one && !expired);
}

pub fn check_expiry_command(enabled: bool, provider: Option<u64>) {
    let action = expiry_command(enabled, provider);
    if let ExpiryCommand::Claim { provider: selected, admit_new } = action {
        assert(provider == Some(selected));
        assert(admit_new ==> enabled);
    }
    let idle = expiry_command(false, None::<u64>);
    let missing = expiry_command(true, None::<u64>);
    let recovery = expiry_command(false, Some(7u64));
    let admission = expiry_command(true, Some(9u64));
    assert(idle is Idle && missing is MissingProvider);
    assert(recovery == ExpiryCommand::Claim { provider: 7u64, admit_new: false });
    assert(admission == ExpiryCommand::Claim { provider: 9u64, admit_new: true });
}

pub fn check_token_length(bytes: usize) {
    let allowed = token_length_allowed(bytes);
    assert(allowed ==> 1 <= bytes <= 4096);
    let empty = token_length_allowed(0);
    let largest = token_length_allowed(4096);
    let oversized = token_length_allowed(4097);
    assert(!empty && largest && !oversized);
}

pub fn check_worker_registration(enabled: bool, provider: bool, blank: bool, nil: bool) {
    let registration = worker_registration(enabled, provider, blank, nil);
    assert(registration is Ready ==> (!enabled || provider) && !blank && !nil);

    let both_missing = worker_registration(true, false, true, true);
    assert(both_missing is MissingProvider); // checks worker_registration_rule as worker-registration with check_worker_registration in registration_requires_the_provider_before_the_worker_identity
    let blank = worker_registration(true, true, true, false);
    let nil = worker_registration(false, false, false, true);
    let ready = worker_registration(false, false, false, false);
    assert(blank is InvalidIncarnation && nil is InvalidIncarnation && ready is Ready);
}

pub fn check_index_batch(entries: usize) {
    let allowed = index_batch_allowed(entries);
    assert(allowed ==> entries > 0 && entries <= 64);
    let empty = index_batch_allowed(0);
    let full = index_batch_allowed(64);
    let oversized = index_batch_allowed(65);
    assert(!empty && full && !oversized); // checks index_batch_rule as index-batch with check_index_batch in ledger_indexes_require_a_complete_batch
}

pub fn check_index_name(bytes: usize, control: bool) {
    let allowed = index_name_allowed(bytes, control);
    assert(allowed ==> !control && bytes > 0 && bytes <= 128);
    let full = index_name_allowed(128, false);
    let oversized = index_name_allowed(129, false);
    let control = index_name_allowed(1, true);
    let empty = index_name_allowed(0, false);
    assert(full && !oversized && !control && !empty); // checks index_name_rule as index-name with check_index_name in index_requires_one_ordered_full_match_and_a_bounded_name
}

} // verus!
