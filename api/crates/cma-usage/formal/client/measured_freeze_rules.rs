use cma_usage::{
    completeness_publication_rules::CompletenessBindings,
    measured_freeze_rules::{measured_freeze_evidence, measured_freeze_hold, measured_freeze_identity, measured_manifest_size_admitted, measured_rejected_sample_bits, measured_rejected_series, measured_sample_hex, MeasuredFreezeEvidence, RejectedSampleBits},
    sandbox_usage_evidence::MeasuredError,
};
use vstd::prelude::*;

verus! {

pub fn new_identity_starts_at_one_and_corrections_keep_the_original_fact() {
    proof { reveal_strlit("retained"); }
    let initial = measured_freeze_identity(None);
    let legacy = measured_freeze_identity(Some(("retained", 0)));
    let maximum = measured_freeze_identity(Some(("retained", i64::MAX as u64 - 1)));
    let exhausted = measured_freeze_identity(Some(("retained", i64::MAX as u64)));
    let invalid = measured_freeze_identity(Some(("retained", u64::MAX)));
    assert((initial matches Some(value) && value.retained_fact.is_none() && value.revision == 1) // checks measured_freeze_identity_rule as measured_freeze_identity with measured_freeze_rules::new_identity_starts_at_one_and_corrections_keep_the_original_fact in measured_freeze_boundary::fact_revision_keeps_original_identity_and_bson_limit
        && (legacy matches Some(value) && value.retained_fact == Some("retained") && value.revision == 1)
        && (maximum matches Some(value) && value.retained_fact == Some("retained") && value.revision == i64::MAX as u64)
        && exhausted.is_none() && invalid.is_none());
}

pub fn immutable_resource_conflict_precedes_existing_holds_and_refresh() {
    proof {
        reveal_strlit("current");
        reveal_strlit("different");
        reveal_strlit("prepared");
        reveal_strlit("physical_attribution_conflict");
    }
    let current = CompletenessBindings {
        compute: Some("current"), compute_generation: Some(1), home: None, home_generation: None,
    };
    let different = CompletenessBindings {
        compute: Some("different"), compute_generation: Some(1), home: None, home_generation: None,
    };
    let conflict = measured_freeze_hold(Some("prepared"), Some("physical_attribution_conflict"), Some(&different), &current);
    let prepared = measured_freeze_hold(Some("prepared"), Some("physical_attribution_conflict"), Some(&current), &current);
    let attribution = measured_freeze_hold(None, Some("physical_attribution_conflict"), None, &current);
    let inspect_refresh = measured_freeze_hold(None, None, Some(&current), &current);
    assert(conflict == Some("immutable_resource_conflict") && prepared == Some("prepared") // checks measured_freeze_hold_rule as measured_freeze_hold with measured_freeze_rules::immutable_resource_conflict_precedes_existing_holds_and_refresh in measured_freeze_boundary::immutable_resource_conflict_has_top_priority
        && attribution == Some("physical_attribution_conflict") && inspect_refresh.is_none());
}

pub fn only_attribution_keeps_rejected_samples() {
    let frozen = measured_freeze_evidence(Ok(7u8));
    let attribution = measured_freeze_evidence::<u8>(Err(MeasuredError::Attribution));
    let invalid = measured_freeze_evidence::<u8>(Err(MeasuredError::Invalid));
    let bounds = measured_freeze_evidence::<u8>(Err(MeasuredError::Bounds));
    let encoding = measured_freeze_evidence::<u8>(Err(MeasuredError::Encoding));
    assert((frozen matches MeasuredFreezeEvidence::Frozen(value) && value == 7) // checks measured_freeze_evidence_rule as measured_freeze_evidence with measured_freeze_rules::only_attribution_keeps_rejected_samples in measured_freeze_boundary::only_attribution_keeps_rejected_samples
        && attribution is RejectedAttribution && invalid is Invalid && bounds is Invalid && encoding is Invalid);
}

pub fn manifest_admits_the_limit_and_refuses_one_more_encoded_byte() {
    let exact = measured_manifest_size_admitted(4_194_304);
    let oversized = measured_manifest_size_admitted(4_194_305);
    assert(exact && !oversized); // checks measured_manifest_size_admitted_rule as measured_manifest_size_admitted with measured_freeze_rules::manifest_admits_the_limit_and_refuses_one_more_encoded_byte in measured_freeze_boundary::manifest_admits_the_limit_and_refuses_one_more_encoded_byte
}

pub fn rejected_sample_hex_preserves_the_high_bit_and_low_digit() {
    proof {
        assert(((0x8000_0000_0000_000au64 >> 60u32) & 15u64) == 8u64) by(bit_vector);
        assert(((0x8000_0000_0000_000au64 >> 56u32) & 15u64) == 0u64) by(bit_vector);
        assert(((0x8000_0000_0000_000au64 >> 0u32) & 15u64) == 10u64) by(bit_vector);
    }
    let bits = measured_sample_hex(0x8000_0000_0000_000au64);
    assert(bits@.len() == 16 && bits@[0] == '8' && bits@[1] == '0' && bits@[15] == 'a'); // checks measured_sample_hex_rule as measured_sample_hex with measured_freeze_rules::rejected_sample_hex_preserves_the_high_bit_and_low_digit in measured_freeze_boundary::rejected_sample_hex_keeps_exact_bit_patterns
}

pub fn rejected_series_keeps_each_timestamp_before_its_value() {
    let valid = vec![
        RejectedSampleBits { timestamp: 0xau64, value: Some(0x8u64) },
        RejectedSampleBits { timestamp: 0x7u64, value: Some(0x3u64) },
    ];
    let missing = vec![RejectedSampleBits { timestamp: 0xau64, value: None }];
    proof {
        assert forall |i: int| 0 <= i < valid@.len() implies (#[trigger] valid@[i]).value.is_some() by {
            assert(i == 0 || i == 1);
        }
        assert(((0xau64 >> 0u32) & 15u64) == 10u64) by(bit_vector);
        assert(((0x8u64 >> 0u32) & 15u64) == 8u64) by(bit_vector);
        assert(((0x7u64 >> 0u32) & 15u64) == 7u64) by(bit_vector);
        assert(((0x3u64 >> 0u32) & 15u64) == 3u64) by(bit_vector);
    }
    let encoded = measured_rejected_series(valid.as_slice());
    let refused = measured_rejected_series(missing.as_slice());
    assert((encoded matches Some(row) && row@.len() == 2 // checks measured_rejected_series_rule as measured_rejected_series with measured_freeze_rules::rejected_series_keeps_each_timestamp_before_its_value in measured_freeze_boundary::rejected_sample_matrix_keeps_empty_rows_and_refuses_missing_values
        && row@[0]@[0]@[15] == 'a' && row@[0]@[1]@[15] == '8'
        && row@[1]@[0]@[15] == '7' && row@[1]@[1]@[15] == '3') && refused.is_none());
}

pub fn rejected_sample_matrix_keeps_empty_rows_and_refuses_a_missing_value() {
    let data = vec![
        Vec::<RejectedSampleBits>::new(),
        vec![RejectedSampleBits { timestamp: 0x3u64, value: Some(0xbu64) }],
    ];
    let invalid = vec![
        vec![RejectedSampleBits { timestamp: 0x3u64, value: Some(0xbu64) }],
        vec![RejectedSampleBits { timestamp: 0x4u64, value: None }],
    ];
    proof {
        assert forall |i: int, j: int| 0 <= i < data@.len() && 0 <= j < data@[i]@.len()
            implies (#[trigger] data@[i]@[j]).value.is_some() by {
            assert(i == 1 && j == 0);
        }
    }
    let encoded = measured_rejected_sample_bits(data.as_slice());
    let refused = measured_rejected_sample_bits(invalid.as_slice());
    assert((encoded matches Some(rows) && rows@.len() == 2 // checks measured_rejected_sample_bits_rule as measured_rejected_sample_bits with measured_freeze_rules::rejected_sample_matrix_keeps_empty_rows_and_refuses_a_missing_value in measured_freeze_boundary::rejected_sample_matrix_keeps_empty_rows_and_refuses_missing_values
        && rows@[0]@.len() == 0 && rows@[1]@.len() == 1) && refused.is_none());
}

}
