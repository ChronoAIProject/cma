use cma_runtime::held_import_rules::*;

#[test]
fn vfs_paths_contract() {
    for (path, component, name) in [
        (
            b"/ledger.sqlite3".as_slice(),
            LedgerComponent::Database,
            b"ledger.sqlite3\0".as_slice(),
        ),
        (
            b"/ledger.sqlite3-journal",
            LedgerComponent::Journal,
            b"ledger.sqlite3-journal\0",
        ),
        (
            b"/ledger.sqlite3-wal",
            LedgerComponent::Wal,
            b"ledger.sqlite3-wal\0",
        ),
        (
            b"/ledger.sqlite3-shm",
            LedgerComponent::SharedMemory,
            b"ledger.sqlite3-shm\0",
        ),
    ] {
        assert_eq!(ledger_component(Some(path)), Some(component));
        assert_eq!(ledger_name(component), name);
    }
    assert_eq!(ledger_component(None), None);
    assert_eq!(ledger_component(Some(b"/ledger.sqlite3-journal/")), None);
    assert_eq!(ledger_full_path(Some(b"ledger.sqlite3"), 15), None);
    assert_eq!(
        ledger_full_path(Some(b"ledger.sqlite3"), 16),
        Some(b"/ledger.sqlite3\0".as_slice())
    );
    assert_eq!(ledger_full_path(Some(b"/ledger.sqlite3"), 16), None);
}

#[test]
fn vfs_open_contract() {
    assert_eq!(
        ledger_open_mode(LedgerComponent::Journal, 22, (0, 2), 64, 128),
        Some(194)
    );
    assert_eq!(
        ledger_open_mode(LedgerComponent::Database, 0, (0, 2), 64, 128),
        Some(0)
    );
    assert_eq!(
        ledger_open_mode(LedgerComponent::Database, 8, (0, 2), 64, 128),
        None
    );
    assert_eq!(
        ledger_open_mode(LedgerComponent::Wal, 0, (0, 2), 64, 128),
        None
    );
}

#[test]
fn vfs_access_contract() {
    assert!(ledger_access_shape(0o100600, 1));
    for (mode, links) in [(0o100640, 1), (0o040600, 1), (0o100600, 2)] {
        assert!(!ledger_access_shape(mode, links));
    }
    assert_eq!(ledger_owned_entry(7, 7, 0), Some(0));
    assert_eq!(ledger_owned_entry(7, 7, 1), Some(1));
    assert_eq!(ledger_owned_entry(7, 8, 1), None);
}

#[test]
fn vfs_delete_contract() {
    assert_eq!(journal_unlink_result(0, true), JournalUnlink::SyncDirectory);
    assert_eq!(journal_unlink_result(0, false), JournalUnlink::Done);
    assert_eq!(journal_unlink_result(-1, true), JournalUnlink::Refuse);
    assert_eq!(
        ledger_delete(Some(LedgerComponent::Journal), 0),
        Some((LedgerComponent::Journal, false))
    );
    assert_eq!(
        ledger_delete(Some(LedgerComponent::Journal), -1),
        Some((LedgerComponent::Journal, true))
    );
    for component in [
        None,
        Some(LedgerComponent::Database),
        Some(LedgerComponent::Wal),
        Some(LedgerComponent::SharedMemory),
    ] {
        assert_eq!(ledger_delete(component, 1), None);
    }
}

#[test]
fn vfs_constants_match_sqlite_and_posix_headers() {
    assert_eq!(SQLITE_OPEN_READWRITE, rusqlite::ffi::SQLITE_OPEN_READWRITE);
    assert_eq!(SQLITE_OPEN_CREATE, rusqlite::ffi::SQLITE_OPEN_CREATE);
    assert_eq!(
        SQLITE_OPEN_DELETEONCLOSE,
        rusqlite::ffi::SQLITE_OPEN_DELETEONCLOSE
    );
    assert_eq!(SQLITE_OPEN_EXCLUSIVE, rusqlite::ffi::SQLITE_OPEN_EXCLUSIVE);
    assert_eq!(FILE_TYPE_MASK, u32::from(libc::S_IFMT));
    assert_eq!(REGULAR_FILE, u32::from(libc::S_IFREG));
}

#[test]
fn vfs_registry_contract() {
    assert_eq!(SQLITE_OK, rusqlite::ffi::SQLITE_OK);
    assert!(sqlite_succeeded(0));
    assert!(!sqlite_succeeded(5));
    assert!(registry_lookup_allowed(RegistryLookup::Default, true));
    assert!(!registry_lookup_allowed(RegistryLookup::Default, false));
    assert!(!registry_lookup_allowed(RegistryLookup::Candidate, true));
    assert!(registry_lookup_allowed(RegistryLookup::Candidate, false));
}

#[test]
fn vfs_access_observation_contract() {
    assert_eq!(
        ledger_access_observation(0, Some(2), 2),
        AccessObservation::Entry
    );
    assert_eq!(
        ledger_access_observation(-1, Some(2), 2),
        AccessObservation::Missing
    );
    assert_eq!(
        ledger_access_observation(-1, Some(13), 2),
        AccessObservation::Refuse
    );
    assert_eq!(
        ledger_access_observation(-1, None, 2),
        AccessObservation::Refuse
    );
}
