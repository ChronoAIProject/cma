use cma_runtime::enforcement::{matches_at, same_bytes};
use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::ledger_import_inventory::{decimal_digit, decimal_prefix};
use cma_runtime::ledger_import_seal::*;
use vstd::prelude::*;

verus! {

pub fn check_seal_header() {
    let header = SealHeader {
        format: b"runtime-ledger-plan-seal-v1", admission: b"import_held",
        writer_exclusion: b"unproved", plan_digest: b"pin", files: 3,
    };
    let pin: &[u8] = b"pin";
    let wrong: &[u8] = b"wrong";
    assert(same_bytes(header.format@, b"runtime-ledger-plan-seal-v1"@));
    assert(same_bytes(header.admission@, b"import_held"@));
    assert(same_bytes(header.writer_exclusion@, b"unproved"@));
    assert(same_bytes(header.plan_digest@, pin@));
    assert(pin@.len() == 3 && wrong@.len() == 5);
    let exact = seal_header_matches(header, pin, 3);
    let excessive = seal_header_matches(header, pin, 2);
    let different = seal_header_matches(header, wrong, 3);
    assert(exact && !excessive && !different); // checks seal_header_rule with ledger_import_seal_client::check_seal_header in ledger_import_seal::seal_requires_the_original_header_pin_and_count
}

pub fn check_plan_header() {
    let plan = PlanHeader {
        format: b"runtime-ledger-plan-v1", admission: b"import_held",
        writer_exclusion: b"unproved", observed_digest: b"pin",
    };
    let pin: &[u8] = b"pin";
    let wrong: &[u8] = b"wrong";
    assert(same_bytes(plan.format@, b"runtime-ledger-plan-v1"@));
    assert(same_bytes(plan.admission@, b"import_held"@));
    assert(same_bytes(plan.writer_exclusion@, b"unproved"@));
    assert(same_bytes(plan.observed_digest@, pin@));
    assert(pin@.len() == 3 && wrong@.len() == 5);
    let exact = seal_plan_header_matches(plan, pin);
    let different = seal_plan_header_matches(plan, wrong);
    assert(exact && !different); // checks seal_plan_header_rule with ledger_import_seal_client::check_plan_header in ledger_import_seal::plan_must_match_the_independently_pinned_digest
}

pub fn check_origin() {
    let actual = PlanOrigin { sandbox: b"a", home: Some(b"b"), generation: 7 };
    let absent = PlanOrigin { sandbox: b"a", home: None, generation: 7 };
    let stale = PlanOrigin { sandbox: b"a", home: Some(b"b"), generation: 6 };
    assert(same_bytes(actual.sandbox@, actual.sandbox@));
    assert(same_bytes(b"b"@, b"b"@));
    let exact = seal_plan_origin_matches(actual, actual);
    let missing = seal_plan_origin_matches(actual, absent);
    let old = seal_plan_origin_matches(actual, stale);
    assert(exact && !missing && !old); // checks seal_plan_origin_rule with ledger_import_seal_client::check_origin in ledger_import_seal::home_identity_and_generation_bind_the_original_sandbox
}

pub fn check_paths() {
    let root = [PathPart::Root];
    let state = [PathPart::Root, PathPart::Parent];
    let transfer = [PathPart::Root, PathPart::Parent, PathPart::Root];
    let plan = PlanPaths { home: &root, state: &state, transfer: &transfer };
    let swapped = PlanPaths { home: &root, state: &transfer, transfer: &state };
    let exact = seal_plan_paths_match(plan, plan);
    let different = seal_plan_paths_match(plan, swapped);
    assert(exact && !different); // checks seal_plan_paths_rule with ledger_import_seal_client::check_paths in ledger_import_seal::plan_preserves_the_three_distinct_roots
}

pub fn check_inventory() {
    let pin: &[u8] = b"pin";
    let wrong: &[u8] = b"wrong";
    assert(same_bytes(pin@, pin@));
    assert(pin@.len() == 3 && wrong@.len() == 5);
    let exact = seal_inventory_matches(pin, 3, pin, 3);
    let different = seal_inventory_matches(pin, 3, wrong, 3);
    let count = seal_inventory_matches(pin, 3, pin, 2);
    assert(exact && !different && !count); // checks seal_inventory_rule with ledger_import_seal_client::check_inventory in ledger_import_seal::inventory_digest_and_count_must_both_match
}

pub fn check_directory_count() {
    let exact = seal_directory_count_matches(5, 3);
    let extra = seal_directory_count_matches(6, 3);
    let missing = seal_directory_count_matches(4, 3);
    assert(exact && !extra && !missing); // checks seal_directory_count_rule with ledger_import_seal_client::check_directory_count in ledger_import_seal::only_the_two_required_metadata_files_may_follow_records
}

pub fn check_metadata_names() {
    let plan: &[u8] = b"plan.json";
    let seal: &[u8] = b"sealed.json";
    assert(same_bytes(plan@, b"plan.json"@));
    assert(same_bytes(seal@, b"sealed.json"@));
    assert(plan@.len() == 9 && seal@.len() == 11);
    let exact = seal_metadata_names_match(plan, seal);
    let reversed = seal_metadata_names_match(seal, plan);
    assert(exact && !reversed); // checks seal_metadata_names_rule with ledger_import_seal_client::check_metadata_names in ledger_import_seal::plan_precedes_the_seal
}

pub fn check_privacy() {
    assert(0o700u32 & 63 == 0 && 0o710u32 & 63 != 0) by (bit_vector);
    let exact = seal_directory_is_private(7, 7, 0o700);
    let shared = seal_directory_is_private(7, 7, 0o710);
    let different = seal_directory_is_private(8, 7, 0o700);
    assert(exact && !shared && !different); // checks seal_directory_privacy_rule with ledger_import_seal_client::check_privacy in ledger_import_seal::directory_requires_the_effective_owner_and_private_mode
}

pub fn check_record_name() {
    proof {
        reveal_byteslit(b"00000001.record");
        reveal_byteslit(b".record");
    }
    let name: &[u8] = b"00000001.record";
    assert(name@.len() == 15 && matches_at(name@, b".record"@, 8));
    assert forall|i: int| 0 <= i < 8 implies decimal_digit(#[trigger] name@[i]) by {}
    reveal_with_fuel(decimal_prefix, 9);
    assert(decimal_prefix(name@, 8) == 1);
    let exact = seal_record_name_matches(1, name);
    let different = seal_record_name_matches(2, name);
    assert(exact && !different); // checks seal_record_name_rule with ledger_import_seal_client::check_record_name in ledger_import_seal::record_name_matches_the_retained_index_exactly
}

}
