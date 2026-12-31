use cma_runtime::ledger_inspection_rules::{
    closed_copy_complete, closed_database_fits, closed_inspection_limits, closed_inspection_metadata,
    copy_releases_reserve, database_stamp_matches, DatabaseStamp, InspectionMetadataHold,
    InspectionMode,
};
use vstd::prelude::*;

verus! {

pub fn check_database_stamp() {
    let current = DatabaseStamp { length: 8, modified: (2, 3), changed: (4, 5) };
    let altered = DatabaseStamp { length: 8, modified: (2, 3), changed: (4, 6) };
    let same = database_stamp_matches(&current, &current);
    let mismatch = database_stamp_matches(&altered, &current);
    assert(same && !mismatch); // checks database_stamp_rule with ledger_inspection_rules_client::check_database_stamp in ledger_inspection_rules::database_stamp_requires_both_original_times_and_length
}

pub fn check_closed_copy_length() {
    let stamp = DatabaseStamp { length: 8, modified: (2, 3), changed: (4, 5) };
    let exact = closed_copy_complete(8, &stamp);
    let shorter = closed_copy_complete(7, &stamp);
    let longer = closed_copy_complete(9, &stamp);
    assert(exact && !shorter && !longer); // checks closed_copy_length_rule with ledger_inspection_rules_client::check_closed_copy_length in ledger_inspection_rules::closed_copy_accepts_only_the_stamped_length
}

pub fn check_copy_reserve() {
    let released = copy_releases_reserve(0);
    let preserved = copy_releases_reserve(1);
    assert(released && !preserved); // checks copy_reserve_rule with ledger_inspection_rules_client::check_copy_reserve in ledger_inspection_rules::stage_mirrors_only_an_exhausted_reserve
}

pub fn check_inspection_limits() {
    let fresh = closed_inspection_limits(InspectionMode::Fresh);
    let retained = closed_inspection_limits(InspectionMode::Retained(2));
    assert(fresh == (524_288u64, true) && retained == (8192u64, false)); // checks closed_inspection_limits_rule with ledger_inspection_rules_client::check_inspection_limits in ledger_inspection_rules::closed_and_retained_inspection_keep_their_distinct_limits
}

pub fn check_inspection_metadata() {
    assert(0o600u32 & 0o077 == 0) by (bit_vector);
    let wrong_type = closed_inspection_metadata(0, false, true, 2, 0o777, 1, 2);
    let wrong_link = closed_inspection_metadata(2, false, true, 2, 0o777, 1, 2);
    let exact = closed_inspection_metadata(2, false, true, 1, 0o600, 2, 2);
    assert(wrong_type == Some(InspectionMetadataHold::Directory) && wrong_link == Some(InspectionMetadataHold::LinkCount) && exact.is_none()); // checks closed_inspection_metadata_rule with ledger_inspection_rules_client::check_inspection_metadata in ledger_inspection_rules::metadata_refuses_at_the_first_original_predicate
}

pub fn check_closed_database_identity() {
    let stamp = DatabaseStamp { length: 8, modified: (2, 3), changed: (4, 5) };
    let original = [(2u64, 3u64), (4, 5), (6, 7)];
    let exact = closed_database_fits(original, (4, 5), &stamp, 8);
    let wrong = closed_database_fits(original, (6, 7), &stamp, 8);
    let oversize = closed_database_fits(original, (4, 5), &stamp, 7);
    assert(exact && !wrong && !oversize); // checks closed_database_identity_rule with ledger_inspection_rules_client::check_closed_database_identity in ledger_inspection_rules::held_database_matches_its_original_slot_and_bound
}

}
