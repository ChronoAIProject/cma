use cma_runtime::enforcement::{lower_hex_digit, lowercase_hex, matches_at, same_bytes};
use cma_runtime::ledger_import_inventory::{decimal_prefix, inventory_name_byte};
use cma_runtime::ledger_import_inventory::{
    canonical_journal_name, inventory_generation_directory, inventory_metadata_row_fits,
    inventory_record_limit, inventory_record_name, inventory_temporary_name,
    GenerationDirectory, InventoryKind, InventoryName,
};
use cma_runtime::ledger_import_inventory::{
    inventory_archive_stamp_matches, inventory_foreign_ledger_format,
    inventory_generation_child, inventory_lookup, inventory_root_identity_matches,
    inventory_scan_origin_is_present, inventory_writer_entry,
};
use cma_runtime::ledger_import_io::Identity;
use vstd::prelude::*;

verus! {

pub fn check_record_limit() {
    let journal = inventory_record_limit(InventoryKind::Journal, 7, 11, 13);
    let workspace = inventory_record_limit(InventoryKind::Workspace, 7, 11, 13);
    let authority = inventory_record_limit(InventoryKind::Authority, 7, 11, 13);
    assert(journal == 11 && workspace == 13 && authority == 7); // checks inventory_record_limit_rule with ledger_import_inventory_client::check_record_limit in ledger_import_inventory::limits_follow_the_original_record_kind
    let installation = inventory_record_limit(InventoryKind::Installation, 7, 11, 13);
    let ownership = inventory_record_limit(InventoryKind::Ownership, 7, 11, 13);
    assert(installation == 2_097_152 && ownership == 4096);
}

pub fn check_metadata_row(count: usize, budget: usize) {
    let exact = inventory_metadata_row_fits(2, 1536);
    let refused = inventory_metadata_row_fits(3, 1536);
    assert(exact && !refused); // checks inventory_metadata_row_rule with ledger_import_inventory_client::check_metadata_row in ledger_import_inventory::only_complete_metadata_rows_fit
    let next = inventory_metadata_row_fits(count, budget);
    assert(next == ((count as int + 1) * 512 <= budget));
}

pub fn check_temporary_name() {
    proof { reveal_byteslit(b".home-"); }
    proof { reveal_byteslit(b".home-AB..tmp"); }
    proof { reveal_byteslit(b".home-A_B.tmp"); }
    proof { reveal_byteslit(b".tmp"); }
    let name: &[u8] = b".home-AB..tmp";
    assert(name@.len() == 13);
    assert(matches_at(name@, b".home-"@, 0));
    assert(matches_at(name@, b".tmp"@, 9));
    assert forall|i: int| 0 <= i < 13 implies inventory_name_byte(#[trigger] name@[i]) by {}
    let invalid: &[u8] = b".home-A_B.tmp";
    assert(invalid@[7] == b'_' && !inventory_name_byte(invalid@[7]));
    let accepted = inventory_temporary_name(name, b".home-", 13);
    let refused = inventory_temporary_name(name, b".home-", 12);
    assert(accepted && !refused); // checks inventory_temporary_rule with ledger_import_inventory_client::check_temporary_name in ledger_import_inventory::temporary_names_keep_the_legacy_grammar_and_bound
    let underscore = inventory_temporary_name(invalid, b".home-", 42);
    assert(!underscore);
}

pub fn check_record_name() {
    proof { reveal_byteslit(b".install-"); }
    proof { reveal_byteslit(b".tmp"); }
    proof { reveal_byteslit(b".workspace-journal-"); }
    proof { reveal_byteslit(b".workspace-journal-AB.tmp"); }
    proof { reveal_byteslit(b"binding.json"); }
    proof { reveal_byteslit(b"install-v2.json"); }
    let binding: &[u8] = b"binding.json";
    assert(same_bytes(binding@, b"binding.json"@));
    assert(binding@.len() == 12);
    assert(!same_bytes(binding@, b"install-v2.json"@));
    assert(binding@[0] == b'b' && b".install-"@[0] == b'.');
    assert(!matches_at(binding@, b".install-"@, 0)) by {
        if matches_at(binding@, b".install-"@, 0) {
            assert(binding@[0int + 0int] == b".install-"@[0]);
        }
    };
    let accepted = inventory_record_name(InventoryKind::Ownership, binding);
    let refused = inventory_record_name(InventoryKind::Installation, binding);
    assert(accepted is Canonical && refused is Invalid); // checks inventory_record_name_rule with ledger_import_inventory_client::check_record_name in ledger_import_inventory::record_names_are_bound_to_their_kind
    let staged_name: &[u8] = b".workspace-journal-AB.tmp";
    assert(staged_name@.len() == 25);
    assert(matches_at(staged_name@, b".workspace-journal-"@, 0));
    assert(matches_at(staged_name@, b".tmp"@, 21));
    assert forall|i: int| 0 <= i < 25 implies inventory_name_byte(#[trigger] staged_name@[i]) by {}
    let staged = inventory_record_name(InventoryKind::Workspace, staged_name);
    assert(staged is Temporary);
}

pub fn check_journal_name() {
    proof { reveal_byteslit(b".json"); }
    proof { reveal_byteslit(b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeF.json"); }
    proof { reveal_byteslit(b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json"); }
    let exact: &[u8] = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef.json";
    let wrong: &[u8] = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdeF.json";
    assert(exact@.len() == 69 && wrong@.len() == 69);
    let ghost stem = exact@.subrange(0, 64);
    assert(stem.len() == 64);
    assert forall|i: int| 0 <= i < 64 implies lower_hex_digit(#[trigger] stem[i]) by {
        assert(stem[i] == exact@[i]);
    }
    assert(lowercase_hex(stem, 64));
    assert(matches_at(exact@, b".json"@, 64));
    let ghost uppercase = wrong@.subrange(0, 64);
    assert(uppercase[63] == b'F');
    assert(!lower_hex_digit(uppercase[63]));
    assert(!lowercase_hex(uppercase, 64));
    let accepted = canonical_journal_name(exact);
    let refused = canonical_journal_name(wrong);
    assert(accepted && !refused); // checks inventory_journal_name_rule with ledger_import_inventory_client::check_journal_name in ledger_import_inventory::canonical_journals_require_64_lowercase_hex_digits
}

pub fn check_generation() {
    proof { reveal_byteslit(b"other"); }
    proof { reveal_byteslit(b"process-generation-"); }
    proof { reveal_byteslit(b"process-generation-+1"); }
    proof { reveal_byteslit(b"process-generation-01"); }
    proof { reveal_byteslit(b"process-generation-1"); }
    proof { reveal_byteslit(b"process-generation-2"); }
    let current: &[u8] = b"process-generation-1";
    let next: &[u8] = b"process-generation-2";
    let other: &[u8] = b"other";
    assert(current@.len() == 20 && next@.len() == 20 && other@.len() == 5);
    assert(matches_at(current@, b"process-generation-"@, 0));
    assert(matches_at(next@, b"process-generation-"@, 0));
    assert(!matches_at(other@, b"process-generation-"@, 0));
    let ghost current_digits = current@.subrange(19, 20);
    let ghost next_digits = next@.subrange(19, 20);
    assert(current_digits.len() == 1 && current_digits[0] == b'1');
    assert(next_digits.len() == 1 && next_digits[0] == b'2');
    reveal_with_fuel(decimal_prefix, 2);
    assert(decimal_prefix(current_digits, 1) == 1);
    assert(decimal_prefix(next_digits, 1) == 2);
    let exact = inventory_generation_directory(current, 1);
    let future = inventory_generation_directory(next, 1);
    let unrelated = inventory_generation_directory(other, 1);
    assert(exact == GenerationDirectory::Generation(1) && future is Invalid && unrelated is Other); // checks inventory_generation_rule with ledger_import_inventory_client::check_generation in ledger_import_inventory::generation_names_are_canonical_and_never_ahead

    let padded_name: &[u8] = b"process-generation-01";
    let plus_name: &[u8] = b"process-generation-+1";
    assert(padded_name@.len() == 21 && plus_name@.len() == 21);
    assert(matches_at(padded_name@, b"process-generation-"@, 0));
    assert(matches_at(plus_name@, b"process-generation-"@, 0));
    assert(padded_name@.subrange(19, 21)[0] == b'0');
    assert(plus_name@.subrange(19, 21)[0] == b'+');
    let padded = inventory_generation_directory(padded_name, 1);
    let plus = inventory_generation_directory(plus_name, 1);
    assert(padded is Invalid && plus is Invalid);
}


pub fn check_inventory_lookup() {
    let rows = [17u64, 29, 43];
    let pinned = inventory_lookup(&rows, 1);
    let absent = inventory_lookup(&rows, 3);
    assert(pinned.is_some() && *pinned.unwrap() == 29 && absent.is_none()); // checks inventory_lookup_rule with ledger_import_inventory_client::check_inventory_lookup in ledger_import_inventory::lookup_requires_the_exact_retained_row
}

pub fn check_inventory_root_identity() {
    let root = Identity { device: 1, inode: 2, bytes: 3, mode: 0o100400, links: 1, modified: (5, 6), changed: (7, 8) };
    let altered = Identity { device: 1, inode: 9, bytes: 3, mode: 0o100400, links: 1, modified: (5, 6), changed: (7, 8) };
    let exact = inventory_root_identity_matches(Some(&root), &root);
    let replaced = inventory_root_identity_matches(Some(&root), &altered);
    let absent = inventory_root_identity_matches(None, &root);
    assert(exact && !replaced && !absent); // checks inventory_root_identity_rule with ledger_import_inventory_client::check_inventory_root_identity in ledger_import_inventory::scan_root_requires_a_present_exact_identity
}

pub fn check_archive_stamp() {
    assert(0o100400u32 & 0o777 == 0o400 && 0o100600u32 & 0o777 != 0o400) by (bit_vector);
    let root = Identity { device: 1, inode: 2, bytes: 3, mode: 0o100400, links: 1, modified: (5, 6), changed: (7, 8) };
    let writable = Identity { device: 1, inode: 2, bytes: 3, mode: 0o100600, links: 1, modified: (5, 6), changed: (7, 8) };
    let exact = inventory_archive_stamp_matches(&root, 3);
    let shortened = inventory_archive_stamp_matches(&root, 4);
    let open = inventory_archive_stamp_matches(&writable, 3);
    assert(exact && !shortened && !open); // checks inventory_archive_stamp_rule with ledger_import_inventory_client::check_archive_stamp in ledger_import_inventory::archive_stamp_binds_the_size_and_sealed_permissions
}

pub fn check_scan_origin() {
    let valid = inventory_scan_origin_is_present(Some("home"), 1);
    let absent = inventory_scan_origin_is_present(None, 1);
    let invalid = inventory_scan_origin_is_present(Some("home"), 0);
    assert(valid && !absent && !invalid); // checks inventory_scan_origin_rule with ledger_import_inventory_client::check_scan_origin in ledger_import_inventory::origin_requires_both_home_and_nonzero_generation
}

pub fn check_foreign_format() {
    proof {
        reveal_byteslit(b"mutation-ledger-v2.current");
        reveal_byteslit(b".mutation-ledger-v2.tmp");
        reveal_byteslit(b"mutable");
        reveal_byteslit(b"mutation-ledger-v2");
        reveal_byteslit(b".mutation-ledger-v2");
    }
    let active: &[u8] = b"mutation-ledger-v2.current";
    let staged: &[u8] = b".mutation-ledger-v2.tmp";
    let unrelated: &[u8] = b"mutable";
    assert(matches_at(active@, b"mutation-ledger-v2"@, 0));
    assert(matches_at(staged@, b".mutation-ledger-v2"@, 0));
    assert(unrelated@.len() == 7);
    let current = inventory_foreign_ledger_format(active);
    let temporary = inventory_foreign_ledger_format(staged);
    let accepted = inventory_foreign_ledger_format(unrelated);
    assert(current && temporary && !accepted); // checks inventory_foreign_format_rule with ledger_import_inventory_client::check_foreign_format in ledger_import_inventory::scan_refuses_active_and_staged_v2_names
}

pub fn check_generation_child() {
    let authority: &[u8] = b"mutation-authority";
    let journals: &[u8] = b"runtime-mutations";
    let other: &[u8] = b"unrelated";
    assert(same_bytes(authority@, b"mutation-authority"@));
    assert(same_bytes(journals@, b"runtime-mutations"@));
    assert(other@.len() == 9);
    let first = inventory_generation_child(authority);
    let second = inventory_generation_child(journals);
    let refused = inventory_generation_child(other);
    assert(first && second && !refused); // checks inventory_generation_child_rule with ledger_import_inventory_client::check_generation_child in ledger_import_inventory::historical_roots_allow_only_original_child_directories
}

pub fn check_writer_entry() {
    proof {
        reveal_byteslit(b"workspace-removal-writer-v1.lock");
        reveal_byteslit(b"workspace-removal-current-v1");
        reveal_byteslit(b".workspace-removal-writer-1.tmp");
        reveal_byteslit(b".workspace-removal-writer-");
        reveal_byteslit(b".tmp");
    }
    let lock: &[u8] = b"workspace-removal-writer-v1.lock";
    let repair: &[u8] = b"workspace-removal-current-v1";
    let staged: &[u8] = b".workspace-removal-writer-1.tmp";
    assert(same_bytes(lock@, b"workspace-removal-writer-v1.lock"@));
    assert(same_bytes(repair@, b"workspace-removal-current-v1"@));
    assert(repair@.len() == 28 && repair@[0] == b'w');
    assert(!matches_at(repair@, b".workspace-removal-writer-"@, 0)) by {
        if matches_at(repair@, b".workspace-removal-writer-"@, 0) {
            assert(repair@[0int + 0int] == b".workspace-removal-writer-"@[0]);
        }
    };
    assert(staged@.len() == 31);
    assert(matches_at(staged@, b".workspace-removal-writer-"@, 0));
    assert(matches_at(staged@, b".tmp"@, 27));
    assert forall|i: int| 0 <= i < staged@.len() implies inventory_name_byte(#[trigger] staged@[i]) by {}
    let current = inventory_writer_entry(lock);
    let held = inventory_writer_entry(repair);
    let temporary = inventory_writer_entry(staged);
    assert(current is Current && held is Unsupported && temporary is Temporary); // checks inventory_writer_entry_rule with ledger_import_inventory_client::check_writer_entry in ledger_import_inventory::writer_evidence_does_not_accept_the_separate_repair_protocol
}

}
