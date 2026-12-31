use cma_runtime::held_storage_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_held_file(mode: u32, links: u64, owner: u32, effective: u32) {
        let allowed = held_file_allowed(mode, links, owner, effective);
        assert(allowed ==> owner == effective && links == 1); // checks held_file_rule as held-storage-file with held_storage_rules_client::check_held_file in held_storage_rules::held_metadata_contract
        assert(0o100600u32 & (0o170000u32 | 0o077u32) == 0o100000u32) by (bit_vector);
        let owner_file = held_file_allowed(0o100600, 1, 3, 3);
        let foreign = held_file_allowed(0o100600, 1, 3, 4);
        assert(owner_file && !foreign);
    }

    pub fn check_allocated_reserve() {
        let exact = allocated_reserve(16_777_216, 32_768, 16_777_216);
        assert(exact); // checks allocated_reserve_rule as held-storage-reserve with held_storage_rules_client::check_allocated_reserve in held_storage_rules::held_metadata_contract
        let sparse = allocated_reserve(16_777_216, 32_767, 16_777_216);
        let wrong_length = allocated_reserve(16_777_215, 32_768, 16_777_216);
        let overflow = allocated_reserve(16_777_216, u64::MAX, 16_777_216);
        assert(!sparse && !wrong_length && !overflow);
    }

    pub fn check_file_offset(signed: i64) {
        let offset = file_offset(signed);
        assert(offset is Some <==> signed >= 0); // checks file_offset_rule as held-storage-offset with held_storage_rules_client::check_file_offset in held_storage_rules::held_transfer_contract
        let zero = file_offset(0);
        let negative = file_offset(-1);
        assert(zero == Some(0u64) && negative is None);
    }

    pub fn check_transfer_window() {
        let window = transfer_window(4, 7);
        assert(window == Some((4usize, 7u64))); // checks transfer_window_rule as held-storage-window with held_storage_rules_client::check_transfer_window in held_storage_rules::held_transfer_contract
        let empty = transfer_window(0, 2);
        let invalid_len = transfer_window(-1, 7);
        let invalid_offset = transfer_window(4, -1);
        assert(empty == Some((0usize, 2u64)) && invalid_len is None && invalid_offset is None);
    }

    pub fn check_read_step() {
        let short = held_read_step(Ok(0), 4);
        assert(short is ZeroFill); // checks read_step_rule as held-storage-read with held_storage_rules_client::check_read_step in held_storage_rules::held_transfer_contract
        let retry = held_read_step(Err(Some(4)), 4);
        let partial = held_read_step(Ok(3), 4);
        let bad = held_read_step(Err(Some(9)), 4);
        assert(retry is Retry && partial == ReadStep::Advance(3) && bad is Refuse);
    }

    pub fn check_signed_file_size(size: u64) {
        let observed = signed_file_size(Some(size));
        assert(observed is Some); // checks signed_file_size_rule as held-storage-size with held_storage_rules_client::check_signed_file_size in held_storage_rules::held_transfer_contract
        let length = signed_file_size(Some(16_384));
        let absent = signed_file_size(None);
        assert(length == Some(16_384i64) && absent is None);
    }

    pub fn check_file_control() {
        let state = held_file_control(1);
        let moved = held_file_control(20);
        let unsupported = held_file_control(19);
        assert(state is LockState && moved is HasMoved && unsupported is Unsupported); // checks file_control_rule as held-storage-control with held_storage_rules_client::check_file_control in held_storage_rules::held_transfer_contract
    }

    pub fn check_directory_sync() {
        proof {
            reveal_byteslit(b"ledger.sqlite3-journal");
            reveal_byteslit(b"ledger.sqlite3");
        }
        let journal = sync_directory_after_file(b"ledger.sqlite3-journal");
        assert(journal); // checks sync_directory_rule as held-storage-sync with held_storage_rules_client::check_directory_sync in held_storage_rules::held_transfer_contract
        let database = sync_directory_after_file(b"ledger.sqlite3");
        assert(!database);
    }

    pub fn check_same_file() {
        let same = same_held_file((3, 9), (3, 9));
        assert(same); // checks same_file_rule as held-storage-identity with held_storage_rules_client::check_same_file in held_storage_rules::held_metadata_contract
        let changed_device = same_held_file((3, 9), (4, 9));
        let changed_inode = same_held_file((3, 9), (3, 10));
        assert(!changed_device && !changed_inode);
    }

    pub fn check_reserved_in_memory(level: i32) {
        let held = reserved_in_memory(level);
        assert(held <==> level >= 2); // checks reserved_in_memory_rule as held-storage-reserved with held_storage_rules_client::check_reserved_in_memory in held_storage_rules::held_lock_contract
        let shared = reserved_in_memory(1);
        let reserved = reserved_in_memory(2);
        assert(!shared && reserved);
    }

    pub fn check_observed_reserved() {
        let free = observed_reserved_lock(0, 2, 2);
        let held = observed_reserved_lock(0, 1, 2);
        let failed = observed_reserved_lock(-1, 1, 2);
        assert(free == Some(0i32) && held == Some(1i32) && failed is None); // checks observed_reserved_rule as held-storage-remote-lock with held_storage_rules_client::check_observed_reserved in held_storage_rules::held_lock_contract
    }

    pub fn check_lock_plan() {
        let plan = lock_plan(0, 1);
        let pending = ByteRange { mode: RangeMode::Read, start: 1_073_741_824, length: 1 };
        let shared = ByteRange { mode: RangeMode::Read, start: 1_073_741_826, length: 510 };
        let clear = ByteRange { mode: RangeMode::Unlock, start: 1_073_741_824, length: 1 };
        assert(plan == LockPlan::Shared(pending, shared, clear)); // checks lock_plan_rule as held-storage-lock with held_storage_rules_client::check_lock_plan in held_storage_rules::held_lock_contract
        let keep = lock_plan(4, 1);
        let invalid = lock_plan(0, 3);
        assert(keep is Keep && invalid is Refuse);
    }

    pub fn check_unlock_plan() {
        let plan = unlock_plan(0);
        assert(plan == UnlockPlan::All(ByteRange { mode: RangeMode::Unlock, start: 1_073_741_824, length: 512 })); // checks unlock_plan_rule as held-storage-unlock with held_storage_rules_client::check_unlock_plan in held_storage_rules::held_lock_contract
        let invalid = unlock_plan(2);
        assert(invalid is Refuse);
    }

    pub fn check_sqlite_status() {
        let cleanup_failed = sqlite_status_precedence(5, 10);
        assert(cleanup_failed == 10); // checks sqlite_status_precedence_rule as held-storage-lock-status with held_storage_rules_client::check_sqlite_status in held_storage_rules::held_lock_contract
        let cleanup_ok = sqlite_status_precedence(5, 0);
        assert(cleanup_ok == 5);
    }

    pub fn check_retained_lock_level() {
        let blocked = retained_lock_level(5, 3, 4);
        assert(blocked == 3); // checks retained_lock_level_rule as held-storage-lock-level with held_storage_rules_client::check_retained_lock_level in held_storage_rules::held_lock_contract
        let acquired = retained_lock_level(0, 3, 4);
        assert(acquired == 4);
    }

    pub fn check_range_result() {
        let busy = range_result(-1, Some(13), 11, 13);
        assert(busy is Busy); // checks range_result_rule as held-storage-lock-range with held_storage_rules_client::check_range_result in held_storage_rules::held_lock_contract
        let failed = range_result(-1, Some(9), 11, 13);
        let success = range_result(0, Some(13), 11, 13);
        assert(failed is Failed && success is Set);
    }

    pub fn check_reserve_release() {
        let plan = reserve_release_plan();
        assert(plan.0@ == b"emergency.reserve\0"@ && plan.1@ == seq![ReserveStep::Truncate(0), ReserveStep::Sync]); // checks reserve_release_rule as held-storage-release with held_storage_rules_client::check_reserve_release in held_storage_rules::held_release_contract
    }
}
