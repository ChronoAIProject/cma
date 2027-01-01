use cma_ops::*;
use vstd::prelude::*;

verus! {

pub fn check_ledger_input_path(absolute: bool, canonical: bool) {
    let valid = ledger_input_path_allowed(true, true);
    assert(valid); // checks ledger_input_path_rule as ledger-input-path with ledger_collection::check_ledger_input_path in ledger_collection_command_boundary::ledger_command_plans_preserve_admission_and_durability
    let relative = ledger_input_path_allowed(false, true);
    assert(!relative);
    let alias = ledger_input_path_allowed(true, false);
    assert(!alias);
    let allowed = ledger_input_path_allowed(absolute, canonical);
    assert(allowed <==> absolute && canonical);
}

pub fn check_ledger_input_file(file: bool, mode: u32, size: u64, limit: u64) {
    let valid = ledger_request_file_allowed(true, 0o100600, 5, 5);
    assert(valid); // checks ledger_request_file_rule as ledger-input-file with ledger_collection::check_ledger_input_file in ledger_collection_command_boundary::ledger_command_plans_preserve_admission_and_durability
    let over = ledger_request_file_allowed(true, 0o100600, 6, 5);
    assert(!over);
    let exposed = ledger_request_file_allowed(true, 0o100640, 5, 5);
    assert(!exposed);
    let allowed = ledger_request_file_allowed(file, mode, size, limit);
    assert(allowed <==> (file && mode % 512 == 384 && size <= limit));
}

pub fn check_ledger_open_file(before: (u64, u64), opened: (u64, u64)) {
    let valid = ledger_same_open_file((1, 5), (1, 5));
    assert(valid); // checks ledger_open_file_rule as ledger-open-file with ledger_collection::check_ledger_open_file in ledger_collection_command_boundary::ledger_command_plans_preserve_admission_and_durability
    let inode_changed = ledger_same_open_file((1, 5), (1, 6));
    assert(!inode_changed);
    let device_changed = ledger_same_open_file((1, 5), (2, 5));
    assert(!device_changed);
    let allowed = ledger_same_open_file(before, opened);
    assert(allowed <==> before.0 == opened.0 && before.1 == opened.1);
}

pub fn check_ledger_destination(directory: bool, canonical: bool, absolute: bool, has_name: bool, mode: u32) {
    let valid = ledger_destination_allowed(true, true, true, true, 0o40700);
    assert(valid); // checks ledger_destination_rule as ledger-destination with ledger_collection::check_ledger_destination in ledger_collection_command_boundary::ledger_command_plans_preserve_admission_and_durability
    let alias = ledger_destination_allowed(true, false, true, true, 0o40700);
    assert(!alias);
    let public = ledger_destination_allowed(true, true, true, true, 0o40750);
    assert(!public);
    let allowed = ledger_destination_allowed(directory, canonical, absolute, has_name, mode);
    assert(allowed <==> directory && canonical && absolute && has_name && mode % 512 == 448);
}


pub fn check_ledger_effects() {
    let plan = ledger_effects();
    assert(plan.output_mode == 0o600); // checks ledger_effects_rule as ledger-effects with ledger_collection::check_ledger_effects in ledger_collection_command_boundary::ledger_command_plans_preserve_admission_and_durability
    assert(plan.observation_timeout_secs == 10);
    assert(plan.writes[0] is Bytes && plan.writes[1] is FileSync && plan.writes[2] is DirectorySync);
}

pub fn check_ledger_truncate(failed: bool) {
    let refused = ledger_truncate(true);
    assert(refused); // checks ledger_truncate_rule as ledger-truncate with ledger_collection::check_ledger_truncate in ledger_collection_command_boundary::ledger_command_plans_preserve_admission_and_durability
    let completed = ledger_truncate(false);
    assert(!completed);
    let trim = ledger_truncate(failed);
    assert(trim <==> failed);
}

pub fn check_ledger_summary(digest: u8, groups: usize, dependencies: u64, bytes: u64) {
    proof! { reveal_strlit("runtime-ledger-authority-summary-v1"); }
    let summary = ledger_summary(digest, groups, dependencies, bytes);
    assert(!summary.apply_authority); // checks ledger_summary_rule as ledger-summary with ledger_collection::check_ledger_summary in ledger_collection_command_boundary::ledger_command_plans_preserve_admission_and_durability
    assert(summary.format@ == "runtime-ledger-authority-summary-v1"@);
    assert(summary.digest == digest && summary.groups == groups);
    assert(summary.dependencies_read == dependencies && summary.source_bytes == bytes);
}

}
