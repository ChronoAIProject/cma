use cma_runtime::ledger_format_io_rules::{
    format_ancestor, format_creation, format_directory_read, format_file_metadata, format_path_state,
    format_payload_size, format_read_probe, lock_operation, writer_lock_size, FormatCreation,
    FormatDirectoryRead, FormatPathObservation, MetadataHold,
};
use vstd::prelude::*;

verus! {

pub fn check_format_file_metadata() {
    assert(0o640u32 & 0o077 != 0) by (bit_vector);
    assert(0o600u32 & 0o077 == 0) by (bit_vector);
    let file = format_file_metadata(false, 2, 0o777, 2, 3, 8193);
    let link = format_file_metadata(true, 2, 0o777, 2, 3, 8193);
    let private = format_file_metadata(true, 1, 0o640, 2, 3, 8193);
    let owner = format_file_metadata(true, 1, 0o600, 2, 3, 8193);
    let size = format_file_metadata(true, 1, 0o600, 3, 3, 8193);
    let admitted = format_file_metadata(true, 1, 0o600, 3, 3, 8192);
    assert(file == Some(MetadataHold::RegularFile) && link == Some(MetadataHold::SingleLink) && private == Some(MetadataHold::PrivateMode) && owner == Some(MetadataHold::EffectiveOwner) && size == Some(MetadataHold::Size) && admitted.is_none()); // checks format_file_metadata_rule with ledger_format_io_rules_client::check_format_file_metadata in ledger_format_io_rules::metadata_reports_the_original_first_failed_predicate
}

pub fn check_format_payload_size() {
    let at_limit = format_payload_size(8192);
    let over_limit = format_payload_size(8193);
    assert(at_limit && !over_limit); // checks format_payload_size_rule with ledger_format_io_rules_client::check_format_payload_size in ledger_format_io_rules::format_metadata_byte_limit_is_inclusive
}

pub fn check_format_read_probe() {
    let limit = format_read_probe();
    assert(limit == 8193); // checks format_read_probe_rule with ledger_format_io_rules_client::check_format_read_probe in ledger_format_io_rules::format_reader_samples_the_first_overflow_byte
}

pub fn check_writer_lock_size() {
    let empty = writer_lock_size(0);
    let nonempty = writer_lock_size(1);
    assert(empty && !nonempty); // checks writer_lock_size_rule with ledger_format_io_rules_client::check_writer_lock_size in ledger_format_io_rules::writer_lock_requires_an_empty_file
}

pub fn check_lock_operation() {
    let existing = lock_operation(false);
    let requested = lock_operation(true);
    proof! {
        reveal_strlit("lock_existing");
        reveal_strlit("exclusive_lock");
    }
    assert(existing.0@ =~= "lock_existing"@ && !existing.1 && requested.0@ =~= "exclusive_lock"@ && requested.1); // checks lock_operation_rule with ledger_format_io_rules_client::check_lock_operation in ledger_format_io_rules::lock_mode_and_diagnostic_name_move_together
}

pub fn check_format_path_state() {
    let found = format_path_state(FormatPathObservation::Found);
    let absent = format_path_state(FormatPathObservation::NotFound);
    let failed = format_path_state(FormatPathObservation::Failed);
    assert(found is Present && absent is Absent && failed is Hold); // checks format_path_state_rule with ledger_format_io_rules_client::check_format_path_state in ledger_format_io_rules::only_not_found_is_an_absent_path
}

pub fn check_format_ancestor() {
    let shape = format_ancestor(true, 5u8);
    let symlink = format_ancestor(false, 5u8);
    assert(shape == Some(5u8) && symlink.is_none()); // checks format_ancestor_rule with ledger_format_io_rules_client::check_format_ancestor in ledger_format_io_rules::retained_ancestor_must_be_a_directory
}

pub fn check_format_directory_read() {
    let present = format_directory_read(true, 6u8);
    let absent = format_directory_read(false, 6u8);
    assert(present == FormatDirectoryRead::Inspect(6u8) && absent is Absent); // checks format_directory_read_rule with ledger_format_io_rules_client::check_format_directory_read in ledger_format_io_rules::only_existing_directories_are_inspected
}

pub fn check_format_creation() {
    let existing = format_creation(true, 9u8);
    let missing = format_creation(false, 9u8);
    assert(existing == FormatCreation::Verify(9u8) && missing is Ascend); // checks format_creation_rule with ledger_format_io_rules_client::check_format_creation in ledger_format_io_rules::directory_creation_reaches_the_first_existing_ancestor
}

}
