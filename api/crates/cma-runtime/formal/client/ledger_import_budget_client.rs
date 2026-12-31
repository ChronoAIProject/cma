use cma_runtime::ledger_import_budget::{
    charge_import_entry, charge_import_metadata, charge_import_read, import_within_deadline,
    Charge, EntryRefusal, ImportLimits, default_import_limits, remaining_import_limits,
};
use vstd::prelude::*;

verus! {

pub fn check_entry_charge() {
    let refused = charge_import_entry(2, 8, 3, 2, 525);
    assert(refused.entries == 3 && refused.metadata == 526 && refused.refusal == Some(EntryRefusal::Entries)); // checks import_entry_rule with ledger_import_budget_client::check_entry_charge in ledger_import_budget::entry_charges_both_counters_before_first_refusal

    let exact = charge_import_entry(2, 8, 3, 3, 526);
    assert(exact.entries == 3 && exact.metadata == 526 && exact.refusal.is_none());
    let metadata_limit = charge_import_entry(2, 8, 3, 3, 525);
    assert(metadata_limit.entries == 3 && metadata_limit.metadata == 526
        && metadata_limit.refusal == Some(EntryRefusal::Metadata));

    let entry_overflow = charge_import_entry(usize::MAX, 8, 3, 0, 0);
    assert(entry_overflow.entries == usize::MAX && entry_overflow.metadata == 8
        && entry_overflow.refusal == Some(EntryRefusal::Overflow));
    let metadata_overflow = charge_import_entry(2, usize::MAX, 3, 2, 0);
    assert(metadata_overflow.entries == 3 && metadata_overflow.metadata == usize::MAX
        && metadata_overflow.refusal == Some(EntryRefusal::Overflow));
}

pub fn check_metadata_charge(metadata: usize, bytes: usize, maximum: usize) {
    let exact = charge_import_metadata(8, 3, 526);
    let refused = charge_import_metadata(8, 3, 525);
    assert(exact == Charge::Within(526) && refused == Charge::Exceeds(526)); // checks import_metadata_rule with ledger_import_budget_client::check_metadata_charge in ledger_import_budget::metadata_has_an_inclusive_limit_and_retains_its_total

    let overflow = charge_import_metadata(0, usize::MAX, usize::MAX);
    assert(overflow is Overflow);
    let next = charge_import_metadata(metadata, bytes, maximum);
    assert(next is Exceeds ==> maximum < metadata as int + 2 * bytes as int + 512);
    assert(next is Within ==> next == Charge::Within((metadata as int + 2 * bytes as int + 512) as usize));
}

pub fn check_read_charge(previous: u64, bytes: u64, maximum: u64) {
    let exact = charge_import_read(8, 3, 11);
    let refused = charge_import_read(8, 3, 10);
    assert(exact == Charge::Within(11) && refused == Charge::Exceeds(11)); // checks import_read_rule with ledger_import_budget_client::check_read_charge in ledger_import_budget::read_retains_the_requested_total_at_a_limit_refusal

    let overflow = charge_import_read(u64::MAX, 1, u64::MAX);
    assert(overflow is Overflow);
    let next = charge_import_read(previous, bytes, maximum);
    assert(next is Exceeds ==> maximum < previous as int + bytes as int <= u64::MAX);
    assert(next is Within ==> next == Charge::Within((previous as int + bytes as int) as u64));
}

pub fn check_deadline(elapsed: u128, deadline: u128) {
    let exact = import_within_deadline(17, 17);
    let refused = import_within_deadline(18, 17);
    assert(exact && !refused); // checks import_deadline_rule with ledger_import_budget_client::check_deadline in ledger_import_budget::deadline_accepts_equality
    let allowed = import_within_deadline(elapsed, deadline);
    assert(allowed == (elapsed <= deadline));
}


pub fn check_default_limits() {
    let limits = default_import_limits();
    assert(limits.entries == 65_536 && limits.bytes == 2_147_483_648 && limits.metadata_bytes == 25_165_824 && limits.deadline == (300, 0)); // checks default_import_limits_rule with ledger_import_budget_client::check_default_limits in ledger_import_budget::default_limits_keep_the_original_capacity_and_deadline
}

pub fn check_remaining_limits() {
    let first = ImportLimits { entries: 3, bytes: 7, metadata_bytes: 11, deadline: (2, 1) };
    let exact = remaining_import_limits(first, (1, 2));
    let second = ImportLimits { entries: 3, bytes: 7, metadata_bytes: 11, deadline: (2, 1) };
    let expired = remaining_import_limits(second, (2, 2));
    assert(exact.entries == 3 && exact.bytes == 7 && exact.metadata_bytes == 11 && exact.deadline == (0, 999_999_999) && expired.deadline == (0, 0)); // checks remaining_import_limits_rule with ledger_import_budget_client::check_remaining_limits in ledger_import_budget::remaining_limits_keep_capacities_and_saturate_elapsed_time
}

}
