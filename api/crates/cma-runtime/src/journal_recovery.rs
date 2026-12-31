//! Runtime journal file admission and process recovery from settled evidence.
use crate::admission::{JournalOperation, JournalStatus};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("journal_recovery_spec.rs");

/// Scan the generation-local tree in addition to durable history precisely when a Home is bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures home_scan_rule(home, result)))]
pub fn home_scan(home: Option<&str>) -> bool {
    home.is_some()
}

/// Open and Close under a retained home bind to exactly the live generation, every other mutation has durable scope.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_generation_rule(home, process, generation, result)))]
pub fn journal_generation(home: Option<&str>, process: JournalOperation, generation: u64) -> Option<u64> {
    if home_scan(home) && matches!(process, JournalOperation::AgentOpen | JournalOperation::AgentClose) { Some(generation) } else { None }
}

/// A physical journal root must be a directory, never an indirect link.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_directory_rule(directory, symlink, result)))]
pub fn journal_directory(directory: bool, symlink: bool) -> bool {
    directory && !symlink
}

/// Reject an oversized V1 record both before allocation and after a bounded read or codec conversion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_extent_rule(length, result)))]
pub fn journal_extent(length: u64) -> bool {
    length <= 1024 * 1024
}

/// Each opened journal handle must be regular and within the full record bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_handle_rule(regular, size, result)))]
pub fn journal_handle(regular: bool, size: u64) -> bool {
    regular && journal_extent(size)
}

/// Canonical names consist of exactly 64 lower-case hexadecimal octets and the JSON suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures digest_name_rule(name, result)))]
pub fn digest_name(name: &[u8]) -> bool {
    if name.len() != 69 || !crate::enforcement::bytes_at(name, b".json", 64) { return false; }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant name@.len() == 69, i <= 64,
            forall|j: int| 0 <= j < i ==> crate::enforcement::lower_hex_digit(#[trigger] name@[j]),
        decreases 64 - i,
    ))]
    while i < 64 {
        let byte = name[i];
        if !(byte >= 48 && byte <= 57 || byte >= 97 && byte <= 102) { return false; }
        i += 1;
    }
    true
}

/// Scratch components accept ASCII letters, decimal digits, dot or dash only.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scratch_octet_rule(byte, result)))]
pub fn scratch_octet(byte: u8) -> bool {
    matches!(byte, 48..=57 | 65..=90 | 97..=122 | 46 | 45)
}

/// A bounded temporary file must bear both journal affixes and consist entirely of allowed name bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures scratch_name_rule(name, result)))]
pub fn scratch_name(name: &[u8]) -> bool {
    if name.len() > 240 || name.len() < 4 || !crate::enforcement::bytes_at(name, b".mutation-journal-", 0)
        || !crate::enforcement::bytes_at(name, b".tmp", name.len() - 4) { return false; }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= name@.len(), name@.len() <= 240,
            forall|j: int| 0 <= j < i ==> scratch_octet_rule(#[trigger] name@[j], true),
        decreases name@.len() - i,
    ))]
    while i < name.len() {
        if !scratch_octet(name[i]) { return false; }
        i += 1;
    }
    true
}

/// Only a completed Close operation suppresses its matching open incarnation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures journal_close_rule(operation, status, result)))]
pub fn journal_close(operation: JournalOperation, status: JournalStatus) -> bool {
    matches!(operation, JournalOperation::AgentClose) && matches!(status, JournalStatus::Completed)
}

/// An open that did not fail remains live until the exact close key appears in the validated history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures living_open_rule(status, closed, result)))]
pub fn living_open(status: JournalStatus, closed: bool) -> bool {
    !matches!(status, JournalStatus::Failed) && !closed
}

/// Only the process open and close streams require publication synchronization during the live scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures synchronize_process_rule(operation, result)))]
pub fn synchronize_process(operation: JournalOperation) -> bool {
    matches!(operation, JournalOperation::AgentOpen | JournalOperation::AgentClose)
}

/// Only a terminal canonical record needs both the file and parent directory synchronized.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_barrier_rule(status, result)))]
pub fn terminal_barrier(status: JournalStatus) -> bool {
    !matches!(status, JournalStatus::Started)
}

/// The canonical and replacement headers must agree on version, sandbox, generation, operation and both digests.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures replacement_header_rule(old, next, result)))]
pub fn replacement_header(old: (u32, &str, Option<u64>, &str, &str, &str), next: (u32, &str, Option<u64>, &str, &str, &str)) -> bool {
    old.0 == next.0 && old.1 == next.1 && old.2 == next.2
        && old.3 == next.3 && old.4 == next.4 && old.5 == next.5
}

/// A replacement may never restart an operation or cross the admitted header.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminal_replacement_rule(status, old, next, result)))]
pub fn terminal_replacement(status: JournalStatus, old: (u32, &str, Option<u64>, &str, &str, &str), next: (u32, &str, Option<u64>, &str, &str, &str)) -> bool {
    terminal_barrier(status) && replacement_header(old, next)
}
