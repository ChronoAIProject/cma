//! Identity and byte equality at the indexed custody BSON boundary.

use crate::completeness_contract::digest;
use crate::measured_index_generation_rules::{
    measured_index_root_days, measured_index_shard_header, IndexedCertificate, IndexedDayEvidence,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("measured_index_model_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexedEnvelopeField<'a> {
    Text { expected: &'a str, observed: Option<&'a str> },
    Long { expected: i64, observed: Option<i64> },
    Unsupported,
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures
    measured_index_field_matches_rule(field, matched)
))]
pub fn measured_index_field_matches(field: &IndexedEnvelopeField<'_>) -> bool {
    match field {
        IndexedEnvelopeField::Text { expected, observed } =>
            matches!(observed, Some(actual) if *actual == *expected),
        IndexedEnvelopeField::Long { expected, observed } => *observed == Some(*expected),
        IndexedEnvelopeField::Unsupported => false,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(matched => ensures
    measured_index_envelope_rule(count, fields, expected_digest, actual_digest, matched)
))]
pub fn measured_index_envelope(
    count: usize,
    fields: &[IndexedEnvelopeField<'_>],
    expected_digest: Option<&str>,
    actual_digest: Option<&str>,
) -> bool {
    if count != fields.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= fields.len(), count == fields.len(),
            forall |i: int| 0 <= i < index ==> measured_index_field_matches_rule(&(#[trigger] fields@[i]), true),
        decreases fields.len() - index,
    ))]
    while index < fields.len() {
        if !measured_index_field_matches(&fields[index]) {
            return false;
        }
        index += 1;
    }
    match expected_digest {
        Some(digest) => matches!(actual_digest, Some(actual) if actual == digest),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(conflict => ensures
    measured_index_source_kind_rule(kind, conflict)
))]
pub fn measured_index_source_kind(kind: &str) -> Option<bool> {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("sample");
        reveal_strlit("conflict");
    }
    if kind == "sample" {
        Some(false)
    } else if kind == "conflict" {
        Some(true)
    } else {
        None
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    measured_index_payload_size_rule(bytes, limit, allowed)
))]
pub fn measured_index_payload_size(bytes: usize, limit: usize) -> bool {
    bytes <= limit
}

#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures
    measured_index_scope_rule(owner, sandbox, allowed)
))]
pub fn measured_index_scope(owner: &str, sandbox: &str) -> bool {
    !owner.is_empty() && !sandbox.is_empty()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct IndexedProjectionEvidence<'a> {
    pub generation: u64,
    pub source_row_id: &'a str,
    pub kind: &'a str,
    pub physical_series_id: &'a str,
    pub physical_sample_id: &'a str,
    pub timestamp_ms: u64,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub evidence_digest: &'a str,
    pub permit_segment: Option<u8>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    measured_index_projection_rule(row, valid)
))]
pub fn measured_index_projection(row: &IndexedProjectionEvidence<'_>) -> bool {
    if row.generation == 0 || !digest(row.physical_series_id) || !digest(row.physical_sample_id)
        || !digest(row.evidence_digest) || !measured_index_scope(row.owner, row.sandbox)
    {
        return false;
    }
    let kind = measured_index_source_kind(row.kind);
    if kind.is_none() {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("sample");
        reveal_strlit("conflict");
        assert(kind == Some(false) || kind == Some(true));
    }
    match row.permit_segment {
        Some(segment) => segment < 64,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(same => ensures
    measured_index_same_projection_rule(left, right, same)
))]
pub fn measured_index_same_projection(
    left: &IndexedProjectionEvidence<'_>,
    right: &IndexedProjectionEvidence<'_>,
) -> bool {
    left.generation == right.generation && left.source_row_id == right.source_row_id
        && left.kind == right.kind && left.physical_series_id == right.physical_series_id
        && left.physical_sample_id == right.physical_sample_id && left.timestamp_ms == right.timestamp_ms
        && left.owner == right.owner && left.sandbox == right.sandbox
        && left.evidence_digest == right.evidence_digest && left.permit_segment == right.permit_segment
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    measured_index_legacy_generation_rule(generation, revision, writer_floor, ready, rows, certification, valid)
))]
pub fn measured_index_legacy_generation(
    generation: u64,
    revision: u64,
    writer_floor: &str,
    ready: bool,
    rows: u64,
    certification: Option<IndexedCertificate<'_>>,
) -> bool {
    if generation == 0 || revision == 0 || !digest(writer_floor) || ready != certification.is_some() {
        return false;
    }
    match certification {
        Some(proof) => proof.rows <= rows && digest(proof.digest),
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum IndexedDirectoryHeader<'a> {
    Legacy {
        generation: u64,
        revision: u64,
        writer_floor: &'a str,
        ready: bool,
        rows: u64,
        certification: Option<IndexedCertificate<'a>>,
    },
    Shard {
        expected_generation: u64,
        generation: u64,
        shard: u8,
        revision: u64,
    },
}

#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures
    measured_index_directory_rule(header, days, limit, valid)
))]
pub fn measured_index_directory(
    header: IndexedDirectoryHeader<'_>,
    days: &[IndexedDayEvidence<'_>],
    limit: usize,
) -> bool {
    let valid_header = match header {
        IndexedDirectoryHeader::Legacy { generation, revision, writer_floor, ready, rows, certification } =>
            measured_index_legacy_generation(generation, revision, writer_floor, ready, rows, certification),
        IndexedDirectoryHeader::Shard { expected_generation, generation, shard, revision } =>
            measured_index_shard_header(expected_generation, generation, shard, revision),
    };
    valid_header && measured_index_root_days(days, limit)
}

#[cfg_attr(verus_keep_ghost, verus_spec(version => ensures
    measured_index_projection_version_rule(permit, version)
))]
pub fn measured_index_projection_version(permit: Option<u8>) -> i64 {
    match permit {
        Some(_) => 2,
        None => 1,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(buckets =>
    requires hour_ms > 0, hours_per_day > 0,
    ensures measured_index_time_buckets_rule(timestamp_ms, hour_ms, hours_per_day, buckets)
))]
pub fn measured_index_time_buckets(
    timestamp_ms: u64, hour_ms: u64, hours_per_day: u64,
) -> (u64, u64) {
    let hour = timestamp_ms / hour_ms;
    (hour, hour / hours_per_day)
}
