//! How a census is read again and compared with the objects of its archive.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("export_rules_spec.rs");

/// The most rows of one archive.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_DOCUMENTS: u64 = 2_000_000;
/// The most bytes of one archive.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const MAX_BYTES: u64 = 34_359_738_368;
/// The usual size of one stored object.
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const CHUNK: usize = 4_194_304;

// Rule — An archive is read again only for its own operation, its own request and its own source.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures archive_historical_request_rule(operation, request, source, same)
))]
pub fn archive_historical_request(operation: bool, request: bool, source: bool) -> bool {
    operation && request && source
}

/// How the present Sandbox row is checked before its census.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveParentCheck {
    Refuse,
    Accepted,
    Source,
}

// Rule — An admitted archive must still be pending. Before its admission, the row must still be the source.
#[cfg_attr(verus_keep_ghost, verus_spec(check =>
    ensures archive_parent_rule(admitted, pending, check)
))]
pub fn archive_parent_check(admitted: bool, pending: bool) -> ArchiveParentCheck {
    if !admitted {
        ArchiveParentCheck::Source
    } else if pending {
        ArchiveParentCheck::Accepted
    } else {
        ArchiveParentCheck::Refuse
    }
}

// Rule — Only an optional collection that does not exist is taken as empty without reading it.
#[cfg_attr(verus_keep_ghost, verus_spec(absent =>
    ensures archive_absent_collection_rule(optional, present, absent)
))]
pub fn archive_collection_absent(optional: bool, present: bool) -> bool {
    optional && !present
}

// Rule — An archive has a fixed limit of rows and of bytes.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed =>
    ensures archive_total_rule(documents, bytes, allowed)
))]
pub fn archive_total_allowed(documents: u64, bytes: u64) -> bool {
    documents <= MAX_DOCUMENTS && bytes <= MAX_BYTES
}

// Rule — A started object is closed when the next row would make it larger than the usual size.
#[cfg_attr(verus_keep_ghost, verus_spec(full =>
    ensures archive_chunk_rule(held, next, full)
))]
pub fn archive_chunk_full(held: usize, next: usize) -> bool {
    held != 0 && (held > CHUNK || next > CHUNK - held)
}

// Rule — Stored bytes are the wanted ones only with the same length and the same content.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures archive_object_rule(bytes, length, content, same)
))]
pub fn archive_object_matches(bytes: u64, length: u64, content: bool) -> bool {
    bytes == length && content
}

// Rule — Bytes belong to a stored digest only when their own digest is the same text.
#[cfg_attr(verus_keep_ghost, verus_spec(same =>
    ensures archive_digest_rule(stored, computed, same)
))]
pub fn archive_digest_matches(stored: &str, computed: &str) -> bool {
    stored == computed
}

/// What a document row adds to the archive.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocumentObjects {
    None,
    Read,
    Refuse,
}

// Rule — A deleted document adds no source bytes. A live one is read only with version one.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures archive_document_rule(deleted, version, step)
))]
pub fn archive_document_objects(deleted: bool, version: Option<i64>) -> DocumentObjects {
    if deleted {
        return DocumentObjects::None;
    }
    match version {
        Some(version) => {
            if version == 1 {
                DocumentObjects::Read
            } else {
                DocumentObjects::Refuse
            }
        }
        None => DocumentObjects::Refuse,
    }
}
