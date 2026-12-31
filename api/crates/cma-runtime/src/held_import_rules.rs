//! Decide the fixed paths and file actions of the held-import SQLite VFS.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("held_import_rules_spec.rs");

use crate::enforcement::exact_bytes;

// SQLite sqlite3.h, flags accepted by the sqlite3_vfs xOpen method.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SQLITE_OPEN_READWRITE: i32 = 0x02;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SQLITE_OPEN_CREATE: i32 = 0x04;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SQLITE_OPEN_DELETEONCLOSE: i32 = 0x08;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SQLITE_OPEN_EXCLUSIVE: i32 = 0x10;

// POSIX sys/stat.h, as defined by the Linux and Darwin C ABI.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const FILE_TYPE_MASK: u32 = 0o170000;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const REGULAR_FILE: u32 = 0o100000;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LedgerComponent {
    Database,
    Journal,
    Wal,
    SharedMemory,
}

#[cfg_attr(verus_keep_ghost, verus_spec(component => ensures vfs_component_rule(path, component)))]
pub fn ledger_component(path: Option<&[u8]>) -> Option<LedgerComponent> {
    let path = path?;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        complete_byte_equality(path@, b"/ledger.sqlite3"@);
        complete_byte_equality(path@, b"/ledger.sqlite3-journal"@);
        complete_byte_equality(path@, b"/ledger.sqlite3-wal"@);
        complete_byte_equality(path@, b"/ledger.sqlite3-shm"@);
        reveal_byteslit(b"/ledger.sqlite3-wal");
        reveal_byteslit(b"/ledger.sqlite3-shm");
        assert(b"/ledger.sqlite3-wal"@[16] != b"/ledger.sqlite3-shm"@[16]);
    }
    if exact_bytes(path, b"/ledger.sqlite3") {
        Some(LedgerComponent::Database)
    } else if exact_bytes(path, b"/ledger.sqlite3-journal") {
        Some(LedgerComponent::Journal)
    } else if exact_bytes(path, b"/ledger.sqlite3-wal") {
        Some(LedgerComponent::Wal)
    } else if exact_bytes(path, b"/ledger.sqlite3-shm") {
        Some(LedgerComponent::SharedMemory)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(name => ensures vfs_name_rule(component, name@)))]
pub fn ledger_name(component: LedgerComponent) -> &'static [u8] {
    match component {
        LedgerComponent::Database => b"ledger.sqlite3\0",
        LedgerComponent::Journal => b"ledger.sqlite3-journal\0",
        LedgerComponent::Wal => b"ledger.sqlite3-wal\0",
        LedgerComponent::SharedMemory => b"ledger.sqlite3-shm\0",
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(full => ensures vfs_full_path_rule(path, capacity, full)))]
pub fn ledger_full_path(path: Option<&[u8]>, capacity: i32) -> Option<&'static [u8]> {
    let full: &[u8] = b"/ledger.sqlite3\0";
    let path = path?;
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        complete_byte_equality(path@, b"ledger.sqlite3"@);
    }
    if capacity >= full.len() as i32 && exact_bytes(path, b"ledger.sqlite3") {
        Some(full)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures vfs_open_rule(
    component, flags, read_modes, create_bit, exclusive_bit, mode
)))]
pub fn ledger_open_mode(
    component: LedgerComponent,
    flags: i32,
    read_modes: (i32, i32),
    create_bit: i32,
    exclusive_bit: i32,
) -> Option<i32> {
    if !matches!(
        component,
        LedgerComponent::Database | LedgerComponent::Journal
    ) || flags & SQLITE_OPEN_DELETEONCLOSE != 0
    {
        return None;
    }
    let read = if flags & SQLITE_OPEN_READWRITE != 0 {
        read_modes.1
    } else {
        read_modes.0
    };
    let create = if flags & SQLITE_OPEN_CREATE != 0 {
        create_bit
    } else {
        0
    };
    let exclusive = if flags & SQLITE_OPEN_EXCLUSIVE != 0 {
        exclusive_bit
    } else {
        0
    };
    Some(read | create | exclusive)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessObservation {
    Entry,
    Missing,
    Refuse,
}

#[cfg_attr(verus_keep_ghost, verus_spec(observed => ensures vfs_access_observation_rule(status, errno, no_entry, observed)))]
pub fn ledger_access_observation(
    status: i32,
    errno: Option<i32>,
    no_entry: i32,
) -> AccessObservation {
    if status == 0 {
        AccessObservation::Entry
    } else if errno == Some(no_entry) {
        AccessObservation::Missing
    } else {
        AccessObservation::Refuse
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures vfs_access_shape_rule(mode, links, allowed)))]
pub fn ledger_access_shape(mode: u32, links: u64) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(
            (mode & 0o170000u32 == 0o100000u32 && mode & 0o077u32 == 0u32)
                == (mode & (0o170000u32 | 0o077u32) == 0o100000u32)
        ) by (bit_vector);
    }
    mode & FILE_TYPE_MASK == REGULAR_FILE && links == 1 && mode & 0o077 == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(exists => ensures vfs_owned_entry_rule(owner, effective, size, exists)))]
pub fn ledger_owned_entry(owner: u32, effective: u32, size: i64) -> Option<i32> {
    if owner != effective {
        None
    } else if size == 0 {
        Some(0)
    } else {
        Some(1)
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures vfs_delete_rule(component, sync, plan)))]
pub fn ledger_delete(
    component: Option<LedgerComponent>,
    sync: i32,
) -> Option<(LedgerComponent, bool)> {
    match component {
        Some(LedgerComponent::Journal) => Some((LedgerComponent::Journal, sync != 0)),
        _ => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JournalUnlink {
    Refuse,
    SyncDirectory,
    Done,
}

#[cfg_attr(verus_keep_ghost, verus_spec(step => ensures vfs_unlink_result_rule(status, sync, step)))]
pub fn journal_unlink_result(status: i32, sync: bool) -> JournalUnlink {
    if status != 0 {
        JournalUnlink::Refuse
    } else if sync {
        JournalUnlink::SyncDirectory
    } else {
        JournalUnlink::Done
    }
}

// SQLite sqlite3.h, success code for sqlite3_initialize and the VFS registry.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SQLITE_OK: i32 = 0;

#[cfg_attr(verus_keep_ghost, verus_spec(ok => ensures vfs_registry_status_rule(status, ok)))]
pub fn sqlite_succeeded(status: i32) -> bool {
    status == SQLITE_OK
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistryLookup {
    Default,
    Candidate,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures vfs_registry_lookup_rule(lookup, found, allowed)))]
pub fn registry_lookup_allowed(lookup: RegistryLookup, found: bool) -> bool {
    match lookup {
        RegistryLookup::Default => found,
        RegistryLookup::Candidate => !found,
    }
}

verus! {
    use crate::enforcement::same_bytes;

    pub proof fn complete_byte_equality(left: Seq<u8>, right: Seq<u8>)
        ensures same_bytes(left, right) <==> left == right
    {
        if same_bytes(left, right) {
            assert forall|i: int| 0 <= i < right.len()
                implies #[trigger] left[i] == right[i] by {
                assert(left[0 + i] == right[i]);
            }
            assert(left =~= right);
        }
    }
}
