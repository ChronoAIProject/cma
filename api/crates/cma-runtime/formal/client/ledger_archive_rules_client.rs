use cma_runtime::ledger_archive_rules::*;
use vstd::prelude::*;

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
}
