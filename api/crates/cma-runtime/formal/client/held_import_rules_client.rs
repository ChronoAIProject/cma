use cma_runtime::held_import_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_component() {
        proof {
            reveal_byteslit(b"ledger.sqlite3-journal");
            reveal_byteslit(b"/ledger.sqlite3-journal/");
            reveal_byteslit(b"/ledger.sqlite3");
            reveal_byteslit(b"/ledger.sqlite3-journal");
            reveal_byteslit(b"/ledger.sqlite3-wal");
            reveal_byteslit(b"/ledger.sqlite3-shm");
        }
        assert(b"ledger.sqlite3-journal"@[0] != b"/ledger.sqlite3"@[0]);
        assert(b"ledger.sqlite3-journal"@[0] != b"/ledger.sqlite3-journal"@[0]);
        assert(b"ledger.sqlite3-journal"@[0] != b"/ledger.sqlite3-wal"@[0]);
        assert(b"ledger.sqlite3-journal"@[0] != b"/ledger.sqlite3-shm"@[0]);
        assert(b"/ledger.sqlite3-journal/"@.len() == 24);
        assert(b"/ledger.sqlite3"@.len() == 15);
        assert(b"/ledger.sqlite3-journal"@.len() == 23);
        assert(b"/ledger.sqlite3-wal"@.len() == 19);
        assert(b"/ledger.sqlite3-shm"@.len() == 19);
        let journal = ledger_component(Some(b"/ledger.sqlite3-journal"));
        assert(journal == Some(LedgerComponent::Journal)); // checks vfs_component_rule as held-vfs-component with held_import_rules_client::check_component in held_import_rules::vfs_paths_contract
        let missing = ledger_component(None);
        let relative = ledger_component(Some(b"ledger.sqlite3-journal"));
        let extra = ledger_component(Some(b"/ledger.sqlite3-journal/"));
        assert(missing is None);
        assert(relative is None);
        assert(extra is None);
    }

    pub fn check_name() {
        let journal = ledger_name(LedgerComponent::Journal);
        assert(journal@ == b"ledger.sqlite3-journal\0"@); // checks vfs_name_rule as held-vfs-name with held_import_rules_client::check_name in held_import_rules::vfs_paths_contract
        let wal = ledger_name(LedgerComponent::Wal);
        assert(wal@ != journal@);
    }

    pub fn check_full_path(capacity: i32) {
        proof {
            reveal_byteslit(b"/ledger.sqlite3");
            reveal_byteslit(b"ledger.sqlite3");
        }
        let result = ledger_full_path(Some(b"ledger.sqlite3"), capacity);
        assert(result is Some <==> capacity >= 16); // checks vfs_full_path_rule as held-vfs-full-path with held_import_rules_client::check_full_path in held_import_rules::vfs_paths_contract
        let full = ledger_full_path(Some(b"ledger.sqlite3"), 16);
        assert(full is Some && full.unwrap()@ == b"/ledger.sqlite3\0"@);
        let invalid = ledger_full_path(Some(b"/ledger.sqlite3"), 16);
        assert(invalid is None);
    }

    pub fn check_open() {
        assert(22i32 & 8i32 == 0i32 && 22i32 & 2i32 != 0i32
            && 22i32 & 4i32 != 0i32 && 22i32 & 16i32 != 0i32) by (bit_vector);
        assert(2i32 | 64i32 | 128i32 == 194i32) by (bit_vector);
        assert(8i32 & 8i32 != 0i32) by (bit_vector);
        let mode = ledger_open_mode(LedgerComponent::Journal, 22, (0, 2), 64, 128);
        assert(mode == Some(194)); // checks vfs_open_rule as held-vfs-open with held_import_rules_client::check_open in held_import_rules::vfs_open_contract
        let temporary = ledger_open_mode(LedgerComponent::Database, 8, (0, 2), 64, 128);
        let wal = ledger_open_mode(LedgerComponent::Wal, 0, (0, 2), 64, 128);
        assert(temporary is None && wal is None);
    }

    pub fn check_access_observation(status: i32, errno: Option<i32>) {
        let result = ledger_access_observation(status, errno, 2);
        assert(result is Missing <==> status != 0 && errno == Some(2i32)); // checks vfs_access_observation_rule as held-vfs-access-observation with held_import_rules_client::check_access_observation in held_import_rules::vfs_access_observation_contract
        let missing = ledger_access_observation(-1, Some(2), 2);
        let denied = ledger_access_observation(-1, Some(13), 2);
        let stale = ledger_access_observation(0, Some(2), 2);
        assert(missing is Missing && denied is Refuse && stale is Entry);
    }

    pub fn check_access_shape() {
        assert(0o100600u32 & (0o170000u32 | 0o077u32) == 0o100000u32) by (bit_vector);
        assert(0o100640u32 & (0o170000u32 | 0o077u32) != 0o100000u32) by (bit_vector);
        assert(0o040600u32 & (0o170000u32 | 0o077u32) != 0o100000u32) by (bit_vector);
        let private = ledger_access_shape(0o100600, 1);
        let shared = ledger_access_shape(0o100640, 1);
        assert(private && !shared); // checks vfs_access_shape_rule as held-vfs-access-shape with held_import_rules_client::check_access_shape in held_import_rules::vfs_access_contract
        let linked = ledger_access_shape(0o100600, 2);
        let directory = ledger_access_shape(0o040600, 1);
        assert(!linked && !directory);
    }

    pub fn check_owned_entry(owner: u32, effective: u32, size: i64) {
        let result = ledger_owned_entry(owner, effective, size);
        assert(result is Some <==> owner == effective); // checks vfs_owned_entry_rule as held-vfs-owned-entry with held_import_rules_client::check_owned_entry in held_import_rules::vfs_access_contract
        let empty = ledger_owned_entry(3, 3, 0);
        let foreign = ledger_owned_entry(3, 4, 0);
        let present = ledger_owned_entry(3, 3, 1);
        assert(empty == Some(0) && foreign is None && present == Some(1));
    }

    pub fn check_delete(sync: i32) {
        let result = ledger_delete(Some(LedgerComponent::Journal), sync);
        assert(result == Some((LedgerComponent::Journal, sync != 0))); // checks vfs_delete_rule as held-vfs-delete with held_import_rules_client::check_delete in held_import_rules::vfs_delete_contract
        let unsynced = ledger_delete(Some(LedgerComponent::Journal), 0);
        let denied = ledger_delete(Some(LedgerComponent::Database), 1);
        assert(unsynced == Some((LedgerComponent::Journal, false)) && denied is None);
    }
}

verus! {
    pub fn check_unlink_result(status: i32) {
        let step = journal_unlink_result(status, true);
        assert(step is SyncDirectory <==> status == 0); // checks vfs_unlink_result_rule as held-vfs-unlink-result with held_import_rules_client::check_unlink_result in held_import_rules::vfs_delete_contract
        let skipped = journal_unlink_result(0, false);
        let failed = journal_unlink_result(-1, true);
        assert(skipped is Done && failed is Refuse);
    }

    pub fn check_registry_status(status: i32) {
        let ok = sqlite_succeeded(status);
        assert(ok <==> status == 0); // checks vfs_registry_status_rule as held-vfs-registry-status with held_import_rules_client::check_registry_status in held_import_rules::vfs_registry_contract
        let ready = sqlite_succeeded(0);
        let busy = sqlite_succeeded(5);
        assert(ready && !busy);
    }

    pub fn check_registry_lookup(found: bool) {
        let allowed = registry_lookup_allowed(RegistryLookup::Candidate, found);
        assert(allowed <==> !found); // checks vfs_registry_lookup_rule as held-vfs-registry-lookup with held_import_rules_client::check_registry_lookup in held_import_rules::vfs_registry_contract
        let default_found = registry_lookup_allowed(RegistryLookup::Default, true);
        let no_default = registry_lookup_allowed(RegistryLookup::Default, false);
        assert(default_found && !no_default);
    }
}
