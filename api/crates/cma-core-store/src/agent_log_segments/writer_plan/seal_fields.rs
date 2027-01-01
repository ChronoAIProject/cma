//! Persisted seal fields and the publication-side BSON size limit.

use super::{preflight::PublicationBinding, rollover::SourceFormat};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("seal_fields_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub(super) const SERIALIZED_SEAL_MAX: usize = 1024 * 1024;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct SealHead<'a> {
    pub binding: PublicationBinding<'a>,
    pub ordinal: i64,
    pub first: i64,
    pub entries: i64,
    pub bytes: i64,
    pub lifetime_entries: i64,
    pub lifetime_bytes: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SealFields<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub operation: &'a str,
    pub format_version: i64,
    pub source_format: &'static str,
    pub storage_kind: &'static str,
    pub ordinal: i64,
    pub start_seq: i64,
    pub end_seq: i64,
    pub entry_count: i64,
    pub encoded_bytes: i64,
    pub prefix_count: i64,
    pub prefix_bytes: i64,
}

// Rule — Capture the current head as a version-one Mongo seal using the selected source format.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures writer_seal_fields_rule(head, source, operation, result)))]
pub fn fields<'a>(head: SealHead<'a>, source: SourceFormat, operation: &'a str) -> SealFields<'a> {
    SealFields {
        agent: head.binding.agent,
        incarnation: head.binding.incarnation,
        operation,
        format_version: 1,
        source_format: match source {
            SourceFormat::Legacy => "legacy_v1",
            SourceFormat::Segmented => "segmented_v1",
        },
        storage_kind: "mongo",
        ordinal: head.ordinal,
        start_seq: head.first,
        end_seq: head.binding.last_seq,
        entry_count: head.entries,
        encoded_bytes: head.bytes,
        prefix_count: head.lifetime_entries,
        prefix_bytes: head.lifetime_bytes,
    }
}

// Rule — Allow publication of a seal whose encoded BSON occupies at most one mebibyte.
#[cfg_attr(verus_keep_ghost, verus_spec(fits => ensures writer_seal_size_rule(encoded, fits)))]
pub fn size_allowed(encoded: usize) -> bool {
    encoded <= SERIALIZED_SEAL_MAX
}
