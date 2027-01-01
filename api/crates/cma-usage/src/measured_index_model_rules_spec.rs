use crate::completeness_contract::digest_valid;
use crate::measured_index_generation_rules::{
    measured_index_root_days_rule, measured_index_shard_header_rule,
};

verus! {
pub open spec fn measured_index_text(value: Option<&str>) -> Option<Seq<char>> {
    match value {
        Some(text) => Some(text@),
        None => None,
    }
}

pub open spec fn measured_index_field_matches_rule(field: &IndexedEnvelopeField<'_>, matched: bool) -> bool {
    matched == match *field {
        IndexedEnvelopeField::Text { expected, observed } => measured_index_text(observed) == Some(expected@),
        IndexedEnvelopeField::Long { expected, observed } => observed == Some(expected),
        IndexedEnvelopeField::Unsupported => false,
    }
}

pub open spec fn measured_index_envelope_rule(
    count: usize, fields: &[IndexedEnvelopeField<'_>], expected_digest: Option<&str>,
    actual_digest: Option<&str>, matched: bool,
) -> bool {
    let parent_matches = expected_digest.is_none()
        || measured_index_text(expected_digest) == measured_index_text(actual_digest);
    let same_fields = count == fields@.len()
        && forall |i: int| 0 <= i < fields@.len()
            ==> measured_index_field_matches_rule(&(#[trigger] fields@[i]), true);
    &&& (same_fields && parent_matches ==> matched)
    &&& (matched ==> same_fields && parent_matches)
}

pub open spec fn measured_index_source_kind_rule(kind: &str, conflict: Option<bool>) -> bool {
    &&& (conflict == Some(false) <==> kind@ == "sample"@)
    &&& (conflict == Some(true) <==> kind@ == "conflict"@)
}

pub open spec fn measured_index_payload_size_rule(bytes: usize, limit: usize, allowed: bool) -> bool {
    allowed == (bytes <= limit)
}

pub open spec fn measured_index_scope_rule(owner: &str, sandbox: &str, allowed: bool) -> bool {
    allowed == (owner@.len() > 0 && sandbox@.len() > 0)
}

pub open spec fn measured_index_projection_rule(row: &IndexedProjectionEvidence<'_>, valid: bool) -> bool {
    valid == (row.generation > 0
        && digest_valid(row.physical_series_id@) && digest_valid(row.physical_sample_id@)
        && digest_valid(row.evidence_digest@) && row.owner@.len() > 0 && row.sandbox@.len() > 0
        && (row.kind@ == "sample"@ || row.kind@ == "conflict"@)
        && (row.permit_segment.is_some() ==> row.permit_segment.unwrap() < 64))
}

pub open spec fn measured_index_same_projection_rule(
    left: &IndexedProjectionEvidence<'_>, right: &IndexedProjectionEvidence<'_>, same: bool,
) -> bool {
    let same_header = left.generation == right.generation && left.source_row_id@ == right.source_row_id@
        && left.kind@ == right.kind@ && left.physical_series_id@ == right.physical_series_id@
        && left.physical_sample_id@ == right.physical_sample_id@ && left.timestamp_ms == right.timestamp_ms
        && left.owner@ == right.owner@ && left.sandbox@ == right.sandbox@
        && left.permit_segment == right.permit_segment;
    let same_digest = left.evidence_digest@ == right.evidence_digest@;
    &&& (same_header && same_digest ==> same)
    &&& (same ==> same_header && same_digest)
}

pub open spec fn measured_index_legacy_generation_rule(
    generation: u64, revision: u64, writer_floor: &str, ready: bool, rows: u64,
    certification: Option<IndexedCertificate<'_>>, valid: bool,
) -> bool {
    let published = match certification {
        Some(proof) => ready && proof.rows <= rows && digest_valid(proof.digest@),
        None => !ready,
    };
    valid == (generation > 0 && revision > 0 && digest_valid(writer_floor@) && published)
}

pub open spec fn measured_index_directory_rule(
    header: IndexedDirectoryHeader<'_>, days: &[IndexedDayEvidence<'_>], limit: usize, valid: bool,
) -> bool {
    let valid_header = match header {
        IndexedDirectoryHeader::Legacy { generation, revision, writer_floor, ready, rows, certification } =>
            measured_index_legacy_generation_rule(generation, revision, writer_floor, ready, rows, certification, true),
        IndexedDirectoryHeader::Shard { expected_generation, generation, shard, revision } =>
            measured_index_shard_header_rule(expected_generation, generation, shard, revision, true),
    };
    let valid_days = measured_index_root_days_rule(days, limit, true);
    &&& (valid_header && valid_days ==> valid)
    &&& (valid ==> valid_header && valid_days)
}

pub open spec fn measured_index_projection_version_rule(permit: Option<u8>, version: i64) -> bool {
    &&& (permit.is_none() ==> version == 1)
    &&& (permit.is_some() ==> version == 2)
}

pub open spec fn measured_index_time_buckets_rule(
    timestamp_ms: u64, hour_ms: u64, hours_per_day: u64, buckets: (u64, u64),
) -> bool {
    &&& buckets.0 as int == timestamp_ms as int / hour_ms as int
    &&& buckets.1 as int == buckets.0 as int / hours_per_day as int
}
}
