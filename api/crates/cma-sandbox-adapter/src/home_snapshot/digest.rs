use cma_runtime_wire::byte_sink::{append_u64, field_u64, ByteSink};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("digest_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotDigestFields<'a> {
    pub capture_id: &'a str,
    pub home_request_sha256: &'a str,
    pub volume_id: &'a str,
    pub receipt_request_sha256: &'a str,
    pub storage_reference: &'a str,
    pub storage_generation: &'a str,
    pub snapshot_class: &'a str,
}

// Rule — Append the snapshot domain, the seven length-prefixed request and receipt values, then the eight-byte epoch.
#[cfg_attr(verus_keep_ghost, verus_spec(
    ensures snapshot_digest_bytes_rule(old(sink).written(), final(sink).written(), fields, epoch),
))]
pub fn append_snapshot_digest(
    sink: &mut impl ByteSink,
    fields: SnapshotDigestFields<'_>,
    epoch: u64,
) {
    sink.append(b"cma-home-snapshot-v1\0");
    field_u64(sink, fields.capture_id);
    field_u64(sink, fields.home_request_sha256);
    field_u64(sink, fields.volume_id);
    field_u64(sink, fields.receipt_request_sha256);
    field_u64(sink, fields.storage_reference);
    field_u64(sink, fields.storage_generation);
    field_u64(sink, fields.snapshot_class);
    append_u64(sink, epoch);
}
