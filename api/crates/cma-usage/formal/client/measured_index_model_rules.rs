use cma_usage::completeness_contract::digest_valid;
use cma_usage::measured_index_generation_rules::{measured_index_root_day_valid, IndexedCertificate, IndexedDayEvidence};
use cma_usage::measured_index_model_rules::*;
use vstd::prelude::*;

verus! {
pub fn check_field_matches() {
    let same = measured_index_field_matches(&IndexedEnvelopeField::Text {
        expected: "record-a", observed: Some("record-a"),
    });
    let other = measured_index_field_matches(&IndexedEnvelopeField::Text {
        expected: "record-a", observed: Some("record-b"),
    });
    let bad_tag = measured_index_field_matches(&IndexedEnvelopeField::Long {
        expected: 7, observed: None,
    });
    proof {
        reveal_strlit("record-a");
        reveal_strlit("record-b");
    }
    assert(same && !other && !bad_tag); // checks measured_index_field_matches_rule as measured_index_field_matches with measured_index_model_rules::check_field_matches in measured_index_boundary::manifest_keeps_types_payload_and_predecessor
}

pub fn check_envelope() {
    let fields = [IndexedEnvelopeField::Long { expected: 7, observed: Some(7) }];
    let same = measured_index_envelope(1, &fields, Some("parent-a"), Some("parent-a"));
    let wrong_parent = measured_index_envelope(1, &fields, Some("parent-a"), Some("parent-b"));
    let absent_parent = measured_index_envelope(1, &fields, Some("parent-a"), None);
    let extra = measured_index_envelope(2, &fields, None, None);
    proof {
        reveal_strlit("parent-a");
        reveal_strlit("parent-b");
        assert forall |i: int| 0 <= i < fields@.len() implies
            (#[trigger] fields@[i]) == fields@[0] by {
            assert(i == 0);
        }
    }
    assert(same && !wrong_parent && !absent_parent && !extra); // checks measured_index_envelope_rule as measured_index_envelope with measured_index_model_rules::check_envelope in measured_index_boundary::manifest_keeps_types_payload_and_predecessor
}

pub fn check_source_kind() {
    let sample = measured_index_source_kind("sample");
    let conflict = measured_index_source_kind("conflict");
    let unknown = measured_index_source_kind("sample ");
    proof {
        reveal_strlit("sample");
        reveal_strlit("conflict");
        reveal_strlit("sample ");
        assert("sample "@.len() == 7);
        assert("sample"@.len() == 6 && "conflict"@.len() == 8);
        assert(unknown.is_some() ==> unknown == Some(false) || unknown == Some(true));
    }
    assert(sample == Some(false) && conflict == Some(true) && unknown.is_none()); // checks measured_index_source_kind_rule as measured_index_source_kind with measured_index_model_rules::check_source_kind in measured_index_boundary::projection_keeps_the_retained_identity_and_bucket_boundaries
}

pub fn check_payload_size() {
    let exact = measured_index_payload_size(8_388_608, 8_388_608);
    let oversized = measured_index_payload_size(8_388_609, 8_388_608);
    assert(exact && !oversized); // checks measured_index_payload_size_rule as measured_index_payload_size with measured_index_model_rules::check_payload_size in measured_index_boundary::legacy_generation_preserves_inclusive_certificate_bound
}

pub fn check_scope() {
    let named = measured_index_scope("owner", "sandbox");
    let no_owner = measured_index_scope("", "sandbox");
    let no_sandbox = measured_index_scope("owner", "");
    proof {
        reveal_strlit("");
        reveal_strlit("owner");
        reveal_strlit("sandbox");
    }
    assert(named && !no_owner && !no_sandbox); // checks measured_index_scope_rule as measured_index_scope with measured_index_model_rules::check_scope in measured_index_boundary::projection_keeps_the_retained_identity_and_bucket_boundaries
}

pub fn check_projection_shape(digest: &str)
    requires digest_valid(digest@),
{
    let mut row = IndexedProjectionEvidence {
        generation: 1, source_row_id: "source", kind: "sample", physical_series_id: digest,
        physical_sample_id: digest, timestamp_ms: 7, owner: "owner", sandbox: "sandbox",
        evidence_digest: digest, permit_segment: Some(63),
    };
    let valid = measured_index_projection(&row);
    row.permit_segment = Some(64);
    let invalid_slot = measured_index_projection(&row);
    row.permit_segment = None;
    row.evidence_digest = "";
    let missing_evidence = measured_index_projection(&row);
    proof {
        reveal_strlit("sample");
        reveal_strlit("owner");
        reveal_strlit("sandbox");
        reveal_strlit("");
        assert(vstd::utf8::encode_utf8(""@).len() == 0);
    }
    assert(valid && !invalid_slot && !missing_evidence); // checks measured_index_projection_rule as measured_index_projection with measured_index_model_rules::check_projection_shape in measured_index_boundary::projection_keeps_the_retained_identity_and_bucket_boundaries
}

pub fn check_same_projection() {
    let retained = IndexedProjectionEvidence {
        generation: 1, source_row_id: "source", kind: "sample", physical_series_id: "series",
        physical_sample_id: "point", timestamp_ms: 7, owner: "owner", sandbox: "sandbox",
        evidence_digest: "old", permit_segment: Some(2),
    };
    let replaced = IndexedProjectionEvidence {
        generation: 1, source_row_id: "source", kind: "sample", physical_series_id: "series",
        physical_sample_id: "point", timestamp_ms: 7, owner: "owner", sandbox: "sandbox",
        evidence_digest: "new", permit_segment: Some(2),
    };
    let unchanged = measured_index_same_projection(&retained, &retained);
    let replaced_evidence = measured_index_same_projection(&retained, &replaced);
    proof {
        reveal_strlit("old");
        reveal_strlit("new");
    }
    assert(unchanged && !replaced_evidence); // checks measured_index_same_projection_rule as measured_index_same_projection with measured_index_model_rules::check_same_projection in measured_index_boundary::projection_keeps_the_retained_identity_and_bucket_boundaries
}

pub fn check_legacy_generation(digest: &str)
    requires digest_valid(digest@),
{
    let legacy = measured_index_legacy_generation(1, 2, digest, true, 17,
        Some(IndexedCertificate { rows: 16, digest }));
    let too_many = measured_index_legacy_generation(1, 2, digest, true, 17,
        Some(IndexedCertificate { rows: 18, digest }));
    let absent = measured_index_legacy_generation(1, 2, digest, true, 17, None);
    assert(legacy && !too_many && !absent); // checks measured_index_legacy_generation_rule as measured_index_legacy_generation with measured_index_model_rules::check_legacy_generation in measured_index_boundary::legacy_generation_preserves_inclusive_certificate_bound
}

pub fn check_directory(digest: &str)
    requires digest_valid(digest@),
{
    let malformed = [IndexedDayEvidence { key: "02", rendered: Some((2u64, "2".to_owned())), digest }];
    let legacy = measured_index_directory(IndexedDirectoryHeader::Legacy {
        generation: 1, revision: 1, writer_floor: digest, ready: false, rows: 0, certification: None,
    }, &[], 1);
    let mismatched_shard = measured_index_directory(IndexedDirectoryHeader::Shard {
        expected_generation: 2, generation: 1, shard: 7, revision: 1,
    }, &[], 1);
    let corrupt_day = measured_index_directory(IndexedDirectoryHeader::Shard {
        expected_generation: 2, generation: 2, shard: 7, revision: 1,
    }, &malformed, 1);
    proof {
        reveal_strlit("02");
        reveal_strlit("2");
        assert(!measured_index_root_day_valid(&malformed@[0]));
    }
    assert(legacy && !mismatched_shard && !corrupt_day); // checks measured_index_directory_rule as measured_index_directory with measured_index_model_rules::check_directory in measured_index_boundary::stored_keys_and_numbers_are_exact
}

pub fn check_projection_version() {
    let old = measured_index_projection_version(None);
    let current = measured_index_projection_version(Some(0));
    assert(old == 1 && current == 2); // checks measured_index_projection_version_rule as measured_index_projection_version with measured_index_model_rules::check_projection_version in measured_index_boundary::projection_keeps_the_retained_identity_and_bucket_boundaries
}

pub fn check_time_buckets() {
    let before = measured_index_time_buckets(86_399_999, 3_600_000, 24);
    let adjacent = measured_index_time_buckets(86_400_000, 3_600_000, 24);
    assert(before == (23u64, 0u64) && adjacent == (24u64, 1u64)); // checks measured_index_time_buckets_rule as measured_index_time_buckets with measured_index_model_rules::check_time_buckets in measured_index_boundary::projection_keeps_the_retained_identity_and_bucket_boundaries
}
}
