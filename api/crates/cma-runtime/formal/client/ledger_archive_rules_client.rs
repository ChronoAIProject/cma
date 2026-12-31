use cma_runtime::ledger_archive_rules::*;
use vstd::prelude::*;
use cma_runtime::retirement_rules::Version;

verus! {
    pub fn check_archive_entry(name: &[u8]) {
        let entry = archive_entry(name);
        assert(name@.len() == 0 ==> entry is Invalid); // checks ledger_archive_entry_rule as ledger-archive-entry with ledger_archive_rules_client::check_archive_entry in ledger_archive_rules::archive_names_select_only_two_completion_files
        let record: &[u8] = &[b'r', b'e', b'c'];
        let nested: &[u8] = &[b'a', b'/', b'b'];
        assert forall|i: int| 0 <= i < record@.len() implies #[trigger] record@[i] != b'/' by {}
        assert(nested@[1] == b'/');
        let ordinary = archive_entry(record);
        let denied = archive_entry(nested);
        assert(ordinary is Ordinary);
        assert(denied is Invalid);
    }

    pub fn check_archive_descriptor(fd: i32) {
        let opened = archive_opened_descriptor(fd);
        assert(fd < 0 ==> opened is None); // checks ledger_archive_open_rule as ledger-archive-open with ledger_archive_rules_client::check_archive_descriptor in ledger_archive_rules::archive_open_requires_the_exact_nonnegative_descriptor
        let lowest = archive_opened_descriptor(0);
        let refused = archive_opened_descriptor(-1);
        assert(lowest == Some(0i32) && refused is None);
    }

    pub fn check_archive_temporary(index: u16, fd: i32, errno: Option<i32>, occupied: i32) {
        let action = archive_temporary(index, fd, errno, occupied);
        assert(fd >= 0 ==> action == ArchiveTemporary::Opened(fd)); // checks ledger_archive_temporary_rule as ledger-archive-temporary with ledger_archive_rules_client::check_archive_temporary in ledger_archive_rules::archive_creation_retries_only_an_occupied_slot_before_the_last_attempt
        let retry = archive_temporary(254, -1, Some(17), 17);
        let exhausted = archive_temporary(255, -1, Some(17), 17);
        let refused = archive_temporary(0, -1, Some(13), 17);
        assert(retry is Retry && exhausted is Hold && refused is Hold);
    }

    pub fn check_archive_barriers() {
        let steps = archive_barriers();
        assert(steps@[0] is FileSync && steps@[1] is Rename && steps@[2] is FinalSync && steps@[3] is DirectorySync); // checks ledger_archive_barriers_rule as ledger-archive-barriers with ledger_archive_rules_client::check_archive_barriers in ledger_archive_rules::archive_barriers_sync_before_rename_and_then_sync_the_new_entry
    }

    pub fn check_archive_withdrawal(original: u64) {
        let rollback = archive_withdrawal(Err(original));
        assert(rollback is Some && rollback.unwrap().0 == original); // checks ledger_archive_withdrawal_rule as ledger-archive-withdrawal with ledger_archive_rules_client::check_archive_withdrawal in ledger_archive_rules::archive_withdrawal_preserves_the_original_error_and_order
        let success = archive_withdrawal::<u64>(Ok(()));
        assert(success is None);
        assert(rollback.unwrap().1@[0] is Neutralize && rollback.unwrap().1@[1] is FileSync && rollback.unwrap().1@[2] is DirectorySync);
    }

    pub fn check_archive_rename(status: i64) {
        let renamed = archive_rename_succeeded(status);
        assert(status != 0 ==> !renamed); // checks ledger_archive_rename_rule as ledger-archive-rename with ledger_archive_rules_client::check_archive_rename in ledger_archive_rules::archive_rename_requires_a_zero_status
        let success = archive_rename_succeeded(0);
        let refused = archive_rename_succeeded(-1);
        assert(success && !refused);
    }

    pub fn check_archive_receipt() {
        let source: &[u8] = &[b's'];
        let observation: &[u8] = &[b'o'];
        let expected = ArchiveReceiptBinding { source, observation, records: 3 };
        let stored = StoredArchiveReceipt { source, observation, records: 3, bytes: 8, complete: true };
        let matched = stored_archive_receipt(expected, stored);
        assert(matched == Some((3u64, 8u64, true))); // checks stored_archive_receipt_rule as ledger-archive-retained-receipt with ledger_archive_rules_client::check_archive_receipt in ledger_archive_rules::stored_archive_receipt_keeps_exact_counts_and_completion
        let wrong_count = stored_archive_receipt(expected, StoredArchiveReceipt { records: 2, ..stored });
        let empty = stored_archive_receipt(expected, StoredArchiveReceipt { bytes: 0, ..stored });
        let uncompleted = stored_archive_receipt(expected, StoredArchiveReceipt { complete: false, ..stored });
        assert(wrong_count is None && empty is None && uncompleted == Some((3u64, 8u64, false)));
    }

    pub fn check_archive_record_order() {
        let left: &[u8] = &[b'a'];
        let right: &[u8] = &[b'b'];
        let older = ArchiveRecordOrder { scope: 3, kind: 1, name: left };
        let newer = ArchiveRecordOrder { scope: 3, kind: 1, name: right };
        let duplicate = archive_record_ordered(Some(older), older);
        assert(!duplicate); // checks archive_record_order_rule as ledger-archive-record-order with ledger_archive_rules_client::check_archive_record_order in ledger_archive_rules::archive_record_order_is_strict_in_scope_kind_and_name
        let first = archive_record_ordered(None, older);
        let later_scope = archive_record_ordered(Some(newer), ArchiveRecordOrder { scope: 4, ..older });
        let earlier_scope = archive_record_ordered(Some(newer), ArchiveRecordOrder { scope: 2, ..older });
        let later_kind = archive_record_ordered(Some(newer), ArchiveRecordOrder { kind: 2, ..older });
        assert(first && later_scope && !earlier_scope && later_kind);
    }

    pub fn check_archive_payload_bytes() {
        let boundary = archive_payload_bytes(u64::MAX - 1, 1);
        let overflow = archive_payload_bytes(u64::MAX, 1);
        assert(overflow is None); // checks archive_payload_bytes_rule as ledger-archive-payload-bytes with ledger_archive_rules_client::check_archive_payload_bytes in ledger_archive_rules::archive_payload_bytes_refuses_the_first_overflow
        assert(boundary == Some(u64::MAX));
    }

    pub fn check_archive_signed_bytes() {
        let accepted = archive_signed_bytes(i64::MAX as u64);
        let refused = archive_signed_bytes(i64::MAX as u64 + 1);
        assert(accepted == Some(i64::MAX)); // checks archive_signed_bytes_rule as ledger-archive-signed-bytes with ledger_archive_rules_client::check_archive_signed_bytes in ledger_archive_rules::archive_sqlite_receipt_preserves_the_last_signed_byte_count
        assert(refused is None);
    }

    pub fn check_archive_schema_layers() {
        let legacy = archive_schema_layers(Version::Legacy);
        let indexed = archive_schema_layers(Version::Indexed);
        let collection = archive_schema_layers(Version::Collection);
        let bounded = archive_schema_layers(Version::Bounded);
        assert(collection.collection && collection.indexed && !collection.bounded); // checks archive_schema_layers_rule as ledger-archive-schema-layers with ledger_archive_rules_client::check_archive_schema_layers in ledger_archive_rules::archive_schema_layers_select_exact_extensions
        assert(!legacy.indexed && !legacy.collection && !legacy.bounded);
        assert(indexed.indexed && !indexed.collection && !indexed.bounded);
        assert(!bounded.indexed && !bounded.collection && bounded.bounded);
    }

    pub fn check_archive_schema_pragma() {
        let mismatch = archive_schema_pragma(2, 1);
        assert(!mismatch); // checks archive_schema_pragma_rule as ledger-archive-schema-pragma with ledger_archive_rules_client::check_archive_schema_pragma in ledger_archive_rules::archive_schema_pragma_requires_the_exact_value
        let matching = archive_schema_pragma(2, 2);
        assert(matching);
    }

    pub fn check_archive_schema_fields() {
        let name: &[u8] = &[b'n'];
        let sql: &[u8] = &[b's'];
        let empty: &[u8] = &[];
        let expected: &[&[u8]] = &[name, sql];
        let swapped: &[&[u8]] = &[name, empty];
        let short: &[&[u8]] = &[name];
        let matching = archive_schema_fields(expected, expected);
        let mismatch = archive_schema_fields(swapped, expected);
        let missing = archive_schema_fields(short, expected);
        assert(!missing); // checks archive_schema_fields_rule as ledger-archive-schema-fields with ledger_archive_rules_client::check_archive_schema_fields in ledger_archive_rules::archive_schema_fields_require_all_fields_in_order
        assert(matching && !mismatch);
    }

    pub fn check_archive_next_row() {
        let last = archive_next_row(3, 4);
        assert(last == Some(4u64)); // checks archive_next_row_rule as ledger-archive-next-row with ledger_archive_rules_client::check_archive_next_row in ledger_archive_rules::archive_next_row_refuses_an_extra_row
        let filled = archive_next_row(4, 4);
        assert(filled is None);
    }

    pub fn check_archive_row_owner() {
        let name: &[u8] = &[b'a'];
        let empty: &[u8] = &[];
        assert(name@.len() == 1 && empty@.len() == 0);
        let missing = archive_row_owner(None, name);
        assert(!missing); // checks archive_row_owner_rule as ledger-archive-row-owner with ledger_archive_rules_client::check_archive_row_owner in ledger_archive_rules::archive_row_owner_refuses_missing_or_foreign_owner
        let matching = archive_row_owner(Some(name), name);
        let foreign = archive_row_owner(Some(empty), name);
        assert(matching && !foreign);
    }

    pub fn check_archive_group_totals() {
        let wrong_bytes = archive_group_totals((3, 8), (3, 9));
        assert(!wrong_bytes); // checks archive_group_totals_rule as ledger-archive-group-totals with ledger_archive_rules_client::check_archive_group_totals in ledger_archive_rules::archive_group_totals_require_both_exact_counts
        let wrong_count = archive_group_totals((2, 8), (3, 8));
        let matching = archive_group_totals((3, 8), (3, 8));
        assert(!wrong_count && matching);
    }
}
