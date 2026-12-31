//! Admission and accounting of detached retirement artifacts.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retirement_stage_rules_spec.rs");

use crate::enforcement::{bytes_at, exact_bytes, lower_hex};
use crate::held_storage_rules::same_held_file;
use crate::mutation_subject::MutationSubject;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Summary<'a> {
    pub format: &'a [u8],
    pub admission: &'a [u8],
    pub writer_exclusion: &'a [u8],
    pub source_mutated: bool,
    pub source_deactivated: bool,
    pub apply_authority: bool,
    pub plan_sha256: &'a [u8],
    pub database_sha256: &'a [u8],
    pub archived_records: u64,
    pub archived_bytes: u64,
    pub candidate_groups: u64,
    pub journal_files: u64,
    pub authority_files: u64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_summary_rule(summary, entry_limit, byte_limit, allowed)))]
pub fn retirement_summary_allowed(summary: Summary<'_>, entry_limit: u64, byte_limit: u64) -> bool {
    let Some(expected_records) = summary.journal_files.checked_add(summary.authority_files) else {
        return false;
    };
    exact_bytes(summary.format, b"runtime-ledger-retirement-archive-v1")
        && exact_bytes(summary.admission, b"retirement_held")
        && exact_bytes(summary.writer_exclusion, b"unproved")
        && !summary.source_mutated
        && !summary.source_deactivated
        && !summary.apply_authority
        && lower_hex(summary.plan_sha256, 64)
        && lower_hex(summary.database_sha256, 64)
        && summary.archived_records <= entry_limit
        && summary.archived_bytes <= byte_limit
        && summary.candidate_groups <= summary.archived_records
        && expected_records == summary.archived_records
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_ready_headers_rule(observed@, expected@, format@, allowed)))]
pub fn retirement_ready_headers(observed: &[u8], expected: &[u8], format: &[u8]) -> bool {
    exact_bytes(observed, expected)
        && exact_bytes(format, b"runtime-ledger-retirement-archive-ready-v1")
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures retirement_private_directory_rule(mode, owner, effective, allowed)))]
pub fn retirement_private_directory(mode: u32, owner: u32, effective: u32) -> bool {
    owner == effective && mode & 0o077 == 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures retirement_receipt_total_rule(records, bytes, complete, new_records, new_bytes, total)))]
pub fn retirement_receipt_total(
    records: u64,
    bytes: u64,
    complete: bool,
    new_records: u64,
    new_bytes: u64,
) -> Option<(u64, u64)> {
    if complete {
        return None;
    }
    Some((
        records.checked_add(new_records)?,
        bytes.checked_add(new_bytes)?,
    ))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceKind {
    Journal,
    Authority,
    Workspace,
    Installation,
    Ownership,
}

#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures retirement_source_kind_rule(source, kind)))]
pub fn retirement_source_kind(source: SourceKind) -> u8 {
    match source {
        SourceKind::Journal => 1,
        SourceKind::Authority => 2,
        SourceKind::Workspace | SourceKind::Installation | SourceKind::Ownership => 0,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(kind => ensures retirement_source_rule(source, temporary, kind)))]
pub fn retirement_source(source: SourceKind, temporary: bool) -> Option<u8> {
    if temporary {
        return None;
    }
    match retirement_source_kind(source) {
        0 => None,
        kind => Some(kind),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(generation => ensures stage_generation_rule(default_generation, scope, generation)))]
pub fn stage_generation(default_generation: u64, scope: u64) -> u64 {
    if scope == 0 {
        default_generation
    } else {
        scope
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(unchanged => ensures stage_database_pair_rule(original, current, unchanged)))]
pub fn stage_database_pair_unchanged(original: [(u64, u64); 2], current: [(u64, u64); 2]) -> bool {
    same_held_file(original[0], current[0]) && same_held_file(original[1], current[1])
}

#[cfg_attr(verus_keep_ghost, verus_spec(remaining => ensures stage_remaining_bytes_rule(limit, length, remaining)))]
pub fn stage_remaining_bytes(limit: u64, length: u64) -> Option<u64> {
    limit.checked_sub(length)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtifactDirectory {
    Envelope,
    Database,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures artifact_directory_rule(layout, count, names, allowed)))]
pub fn artifact_directory_allowed(
    layout: ArtifactDirectory,
    count: usize,
    names: [Option<&[u8]>; 3],
) -> bool {
    if count != 3 {
        return false;
    }
    let [Some(first), Some(second), Some(third)] = names else {
        return false;
    };
    let (one, two, three): (&[u8], &[u8], &[u8]) = match layout {
        ArtifactDirectory::Envelope => (b"database", b"observation.json", b"ready.json"),
        ArtifactDirectory::Database => (b"emergency.reserve", b"ledger.sqlite3", b"writer.lock"),
    };
    exact_bytes(first, one) && exact_bytes(second, two) && exact_bytes(third, three)
}

#[cfg_attr(verus_keep_ghost, verus_spec(ready => ensures retirement_close_result_rule(operation, close, ready)))]
pub fn retirement_close_result<T, E>(
    operation: Result<T, E>,
    close: Result<(), E>,
) -> Result<T, E> {
    let result = operation?;
    close?;
    Ok(result)
}

#[cfg_attr(verus_keep_ghost, verus_spec(parts => ensures retirement_identity_fields_rule(plan@, observation@, parts)))]
pub fn retirement_identity_fields<'a>(plan: &'a [u8], observation: &'a [u8]) -> [&'a [u8]; 3] {
    [
        b"chrono.runtime.ledger.retirement.archive.v1\0",
        plan,
        observation,
    ]
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ArtifactFileIdentity {
    pub device: u64,
    pub inode: u64,
    pub bytes: u64,
    pub mode: u32,
    pub links: u64,
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}

#[cfg_attr(verus_keep_ghost, verus_spec(unchanged => ensures artifact_file_identity_rule(original, current, unchanged)))]
pub fn artifact_file_unchanged(
    original: ArtifactFileIdentity,
    current: ArtifactFileIdentity,
) -> bool {
    original.device == current.device
        && original.inode == current.inode
        && original.bytes == current.bytes
        && original.mode == current.mode
        && original.links == current.links
        && original.modified.0 == current.modified.0
        && original.modified.1 == current.modified.1
        && original.changed.0 == current.changed.0
        && original.changed.1 == current.changed.1
}

/// No detached output may be the backup, its ancestor, or its descendant.
#[cfg_attr(verus_keep_ghost, verus_spec(overlap => ensures artifact_path_overlap_rule(left@, right@, overlap)))]
pub fn artifact_paths_overlap(left: &[&[u8]], right: &[&[u8]]) -> bool {
    let common = left.len().min(right.len());
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= common,
            common <= left@.len(), common <= right@.len(),
            common == left@.len() || common == right@.len(),
            forall|i: int| 0 <= i < index ==> same_bytes(#[trigger] left@[i]@, right@[i]@),
        decreases common - index,
    ))]
    while index < common {
        if !exact_bytes(left[index], right[index]) {
            return false;
        }
        index += 1;
    }
    true
}

/// Recheck every open and every close outside the legacy `:close:v1` form.
#[cfg_attr(verus_keep_ghost, verus_spec(selected => ensures staged_process_record_rule(subject, operation@, selected)))]
pub fn staged_process_record(subject: MutationSubject<'_>, operation: &[u8]) -> bool {
    match subject {
        MutationSubject::OpenAgent { .. } => true,
        MutationSubject::CloseAgent { .. } => {
            let legacy = b":close:v1";
            operation.len() < legacy.len()
                || !bytes_at(operation, legacy, operation.len() - legacy.len())
        }
        _ => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures artifact_canonical_id_rule(raw@, canonical, allowed)))]
pub fn artifact_canonical_id(raw: &[u8], canonical: Option<&[u8]>) -> bool {
    match canonical {
        Some(canonical) => exact_bytes(raw, canonical),
        None => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures artifact_sealed_file_rule(mode, links, allowed)))]
pub fn artifact_sealed_file(mode: u32, links: u64) -> bool {
    mode & 0o777 == 0o400 && links == 1
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ArtifactSizedFile {
    WriterLock,
    EmergencyReserve,
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures artifact_file_length_rule(file, actual, reserve_bytes, allowed)))]
pub fn artifact_file_length_allowed(
    file: ArtifactSizedFile,
    actual: u64,
    reserve_bytes: u64,
) -> bool {
    let expected = match file {
        ArtifactSizedFile::WriterLock => 0,
        ArtifactSizedFile::EmergencyReserve => reserve_bytes,
    };
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ManifestWriteError {
    FileTooLarge,
    Other,
}

#[cfg_attr(verus_keep_ghost, verus_spec(minimum => ensures manifest_capacity_rule(error, maximum, minimum)))]
pub fn manifest_capacity_error(error: ManifestWriteError, maximum: u64) -> Option<u128> {
    match error {
        ManifestWriteError::FileTooLarge => Some(u128::from(maximum) + 1),
        ManifestWriteError::Other => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum StageFill<T, E> {
    Finish(T),
    Abort(E),
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures stage_after_fill_rule(filled, next)))]
pub fn stage_after_fill<T, E>(filled: Result<(T, T, u64), E>) -> StageFill<(T, T, u64), E> {
    match filled {
        Ok((directory, file, count)) => StageFill::Finish((directory, file, count)),
        Err(error) => StageFill::Abort(error),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(total => ensures stage_process_total_rule(count, verified, total)))]
pub fn stage_process_total(count: u64, verified: bool) -> Option<u64> {
    count.checked_add(if verified { 1 } else { 0 })
}

// POSIX mkdirat return values. https://pubs.opengroup.org/onlinepubs/9799919799/functions/mkdir.html
#[cfg_attr(verus_keep_ghost, verus_spec(created => ensures artifact_created_rule(status, created)))]
pub fn artifact_directory_created(status: i32) -> bool {
    status == 0
}
