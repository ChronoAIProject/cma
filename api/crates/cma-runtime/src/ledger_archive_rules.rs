//! Exact admission and durability order for a detached ledger archive.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

use crate::checkpoint_layout::checkpoint_name_ordered;
use crate::enforcement::exact_bytes;
use crate::retirement_rules::Version;

#[cfg(verus_keep_ghost)]
include!("ledger_archive_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveEntry {
    Invalid,
    Ordinary,
    Completion,
}

#[cfg_attr(verus_keep_ghost, verus_spec(entry => ensures ledger_archive_entry_rule(name@, entry)))]
pub fn archive_entry(name: &[u8]) -> ArchiveEntry {
    if name.is_empty() || exact_bytes(name, b".") || exact_bytes(name, b"..") {
        return ArchiveEntry::Invalid;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= name@.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] name@[i] != b'/',
        decreases name@.len() - index,
    ))]
    while index < name.len() {
        if name[index] == b'/' {
            return ArchiveEntry::Invalid;
        }
        index += 1;
    }
    if exact_bytes(name, b"ready.json") || exact_bytes(name, b"sealed.json") {
        ArchiveEntry::Completion
    } else {
        ArchiveEntry::Ordinary
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(opened => ensures ledger_archive_open_rule(fd, opened)))]
pub fn archive_opened_descriptor(fd: i32) -> Option<i32> {
    if fd >= 0 {
        Some(fd)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveTemporary {
    Opened(i32),
    Retry,
    Hold,
}

#[cfg_attr(verus_keep_ghost, verus_spec(action => ensures ledger_archive_temporary_rule(index, fd, errno, already_exists, action)))]
pub fn archive_temporary(
    index: u16,
    fd: i32,
    errno: Option<i32>,
    already_exists: i32,
) -> ArchiveTemporary {
    if let Some(opened) = archive_opened_descriptor(fd) {
        ArchiveTemporary::Opened(opened)
    } else if errno == Some(already_exists) && index < 255 {
        ArchiveTemporary::Retry
    } else {
        ArchiveTemporary::Hold
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveBarrier {
    FileSync,
    Rename,
    FinalSync,
    DirectorySync,
}

#[cfg_attr(verus_keep_ghost, verus_spec(steps => ensures ledger_archive_barriers_rule(steps)))]
pub fn archive_barriers() -> [ArchiveBarrier; 4] {
    use ArchiveBarrier::{DirectorySync, FileSync, FinalSync, Rename};
    [FileSync, Rename, FinalSync, DirectorySync]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveWithdrawal {
    Neutralize,
    FileSync,
    DirectorySync,
}

#[cfg_attr(verus_keep_ghost, verus_spec(withdrawal => ensures ledger_archive_withdrawal_rule(publication, withdrawal)))]
pub fn archive_withdrawal<E>(publication: Result<(), E>) -> Option<(E, [ArchiveWithdrawal; 3])> {
    use ArchiveWithdrawal::{DirectorySync, FileSync, Neutralize};
    match publication {
        Ok(()) => None,
        Err(error) => Some((error, [Neutralize, FileSync, DirectorySync])),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(renamed => ensures ledger_archive_rename_rule(status, renamed)))]
pub fn archive_rename_succeeded(status: i64) -> bool {
    status == 0
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArchiveReceiptBinding<'a> {
    pub source: &'a [u8],
    pub observation: &'a [u8],
    pub records: u32,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct StoredArchiveReceipt<'a> {
    pub source: &'a [u8],
    pub observation: &'a [u8],
    pub records: i64,
    pub bytes: i64,
    pub complete: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures stored_archive_receipt_rule(expected, stored, result)))]
pub fn stored_archive_receipt(
    expected: ArchiveReceiptBinding<'_>,
    stored: StoredArchiveReceipt<'_>,
) -> Option<(u64, u64, bool)> {
    if !exact_bytes(stored.source, expected.source)
        || !exact_bytes(stored.observation, expected.observation)
        || stored.records != i64::from(expected.records)
        || stored.bytes <= 0
    {
        return None;
    }
    Some((stored.records as u64, stored.bytes as u64, stored.complete))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArchiveRecordOrder<'a> {
    pub scope: u64,
    pub kind: u8,
    pub name: &'a [u8],
}

#[cfg_attr(verus_keep_ghost, verus_spec(ordered => ensures archive_record_order_rule(previous, current, ordered)))]
pub fn archive_record_ordered(
    previous: Option<ArchiveRecordOrder<'_>>,
    current: ArchiveRecordOrder<'_>,
) -> bool {
    let Some(previous) = previous else {
        return true;
    };
    if previous.scope != current.scope {
        return previous.scope < current.scope;
    }
    if previous.kind != current.kind {
        return previous.kind < current.kind;
    }
    !exact_bytes(previous.name, current.name)
        && checkpoint_name_ordered(previous.name, current.name)
}

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures archive_payload_bytes_rule(previous, additional, total)))]
pub fn archive_payload_bytes(previous: u64, additional: u64) -> Option<u64> {
    previous.checked_add(additional)
}

#[cfg_attr(verus_keep_ghost, verus_spec(signed => ensures archive_signed_bytes_rule(bytes, signed)))]
pub fn archive_signed_bytes(bytes: u64) -> Option<i64> {
    if bytes > i64::MAX as u64 {
        None
    } else {
        Some(bytes as i64)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchiveSchemaLayers {
    pub indexed: bool,
    pub collection: bool,
    pub bounded: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(layers => ensures archive_schema_layers_rule(version, layers)))]
pub fn archive_schema_layers(version: Version) -> ArchiveSchemaLayers {
    ArchiveSchemaLayers {
        indexed: matches!(version, Version::Indexed | Version::Collection),
        collection: matches!(version, Version::Collection),
        bounded: matches!(version, Version::Bounded),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures archive_schema_pragma_rule(observed, expected, matched)))]
pub fn archive_schema_pragma(observed: i64, expected: i64) -> bool {
    observed == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures archive_schema_fields_rule(observed@, expected@, matched)))]
pub fn archive_schema_fields(observed: &[&[u8]], expected: &[&[u8]]) -> bool {
    if observed.len() != expected.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            observed@.len() == expected@.len(),
            index <= observed@.len(),
            forall|i: int| 0 <= i < index ==> same_bytes((#[trigger] observed@[i])@, expected@[i]@),
        decreases observed@.len() - index,
    ))]
    while index < observed.len() {
        if !exact_bytes(observed[index], expected[index]) {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures archive_next_row_rule(records, limit, next)))]
pub fn archive_next_row(records: u64, limit: u64) -> Option<u64> {
    if records < limit {
        Some(records + 1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures archive_row_owner_rule(observed, expected@, accepted)))]
pub fn archive_row_owner(observed: Option<&[u8]>, expected: &[u8]) -> bool {
    match observed {
        Some(owner) => exact_bytes(owner, expected),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures archive_group_totals_rule(observed, expected, matched)))]
pub fn archive_group_totals(observed: (u64, u64), expected: (u64, u64)) -> bool {
    observed.0 == expected.0 && observed.1 == expected.1
}
