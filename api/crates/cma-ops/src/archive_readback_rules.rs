//! Exact evidence and reconstruction checks for a retained retirement archive.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("archive_readback_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ArchiveFileContents {
    Regular { length: u64 },
    NonFile,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ArchivePolicy<'a> {
    pub format: u32,
    pub bucket: &'a str,
    pub metageneration: &'a str,
    pub permanent_hold: bool,
    pub private_uniform_access: bool,
    pub independent_read_only: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures archive_manifest_header_rule(format, operation, expected, valid)))]
pub fn archive_manifest_header(format: u32, operation: &str, expected: &str) -> bool {
    format == 1 && operation == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures archive_digest_agrees_rule(actual, expected, same)))]
pub fn archive_digest_agrees(actual: &str, expected: &str) -> bool {
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures archive_original_bytes_rule(actual@, expected@, same)))]
pub fn archive_original_bytes(actual: &[u8], expected: &[u8]) -> bool {
    if actual.len() != expected.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= actual.len(), actual.len() == expected.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] actual@[i] == expected@[i],
        decreases actual.len() - index
    ))]
    while index < actual.len() {
        if actual[index] != expected[index] {
            return false;
        }
        index += 1;
    }
    true
}

#[cfg_attr(verus_keep_ghost, verus_spec(contents => ensures archive_file_contents_rule(regular, objects, length, contents)))]
pub fn archive_file_contents(
    regular: bool,
    objects: usize,
    length: u64,
) -> Option<ArchiveFileContents> {
    if regular {
        Some(ArchiveFileContents::Regular { length })
    } else if objects == 0 {
        Some(ArchiveFileContents::NonFile)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures archive_file_rebuilt_rule(contents, bytes, actual, expected, valid)))]
pub fn archive_file_rebuilt(
    contents: &ArchiveFileContents,
    bytes: u64,
    actual: &str,
    expected: &str,
) -> bool {
    archive_digest_agrees(actual, expected)
        && match contents {
            ArchiveFileContents::Regular { length } => archive_reconstruction_size(bytes, *length),
            ArchiveFileContents::NonFile => true,
        }
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures archive_reconstruction_size_rule(actual, expected, valid)))]
pub fn archive_reconstruction_size(actual: u64, expected: u64) -> bool {
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures archive_database_extent_rule(documents, expected_documents, bytes, expected_bytes, valid)))]
pub fn archive_database_extent(
    documents: u64,
    expected_documents: u64,
    bytes: u64,
    expected_bytes: u64,
) -> bool {
    documents == expected_documents && bytes == expected_bytes
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures archive_role_has_records_rule(records, valid)))]
pub fn archive_role_has_records(records: usize) -> bool {
    records != 0
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures archive_role_retained_rule(roles@, role, valid)))]
pub fn archive_role_retained(roles: &[&str], role: &str) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= roles.len(),
            forall|i: int| 0 <= i < index ==> #[trigger] roles@[i]@ != role@,
        decreases roles.len() - index
    ))]
    while index < roles.len() {
        if roles[index] == role {
            return true;
        }
        index += 1;
    }
    false
}

/// An absent width requests the next four-byte header. A decoded document is at least five bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(end => ensures archive_bson_extent_rule(data, offset, width, end)))]
pub fn archive_bson_extent(data: usize, offset: usize, width: Option<i32>) -> Option<usize> {
    let width = match width {
        None => 4,
        Some(width) if width >= 5 => width as usize,
        Some(_) => return None,
    };
    if offset <= data && width <= data - offset {
        Some(offset + width)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures archive_bson_record_rule(unique, documents, next)))]
pub fn archive_bson_record(unique: bool, documents: u64) -> Option<u64> {
    if unique {
        documents.checked_add(1)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures archive_policy_agrees_rule(expected, observed, accepted)))]
pub fn archive_policy_agrees(expected: ArchivePolicy<'_>, observed: ArchivePolicy<'_>) -> bool {
    expected.format == observed.format
        && expected.bucket == observed.bucket
        && expected.metageneration == observed.metageneration
        && expected.permanent_hold == observed.permanent_hold
        && expected.private_uniform_access == observed.private_uniform_access
        && expected.independent_read_only == observed.independent_read_only
}

#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures archive_private_output_rule(mode)))]
pub fn archive_private_output() -> u32 {
    0o600
}
