use cma_usage::{
    completeness_publication_rules::CompletenessBindings,
    measured_freeze_rules::{measured_freeze_hold, measured_freeze_identity},
};

#[test]
fn fact_revision_keeps_original_identity_and_bson_limit() {
    let new = measured_freeze_identity(None).unwrap();
    assert_eq!((new.retained_fact, new.revision), (None, 1));
    for (prior, expected) in [(0, 1), (7, 8), (i64::MAX as u64 - 1, i64::MAX as u64)] {
        let plan = measured_freeze_identity(Some(("existing-fact", prior))).unwrap();
        assert_eq!(
            (plan.retained_fact, plan.revision),
            (Some("existing-fact"), expected)
        );
    }
    assert!(measured_freeze_identity(Some(("existing-fact", i64::MAX as u64))).is_none());
    assert!(measured_freeze_identity(Some(("existing-fact", u64::MAX))).is_none());
}

#[test]
fn immutable_resource_conflict_has_top_priority() {
    let matching = CompletenessBindings {
        compute: Some("runtime"),
        compute_generation: Some(6),
        home: Some("home"),
        home_generation: Some("generation"),
    };
    let changed = CompletenessBindings {
        compute_generation: Some(7),
        ..matching
    };
    let attribution = Some("physical_attribution_conflict");

    assert_eq!(
        measured_freeze_hold(Some("prepared"), attribution, Some(&changed), &matching),
        Some("immutable_resource_conflict"),
    );
    assert_eq!(
        measured_freeze_hold(Some("prepared"), attribution, Some(&matching), &matching),
        Some("prepared"),
    );
    assert_eq!(
        measured_freeze_hold(None, attribution, None, &matching),
        attribution
    );
    assert_eq!(
        measured_freeze_hold(None, None, Some(&matching), &matching),
        None
    );
}

#[test]
fn only_attribution_keeps_rejected_samples() {
    use cma_usage::{
        measured_freeze_rules::{measured_freeze_evidence, MeasuredFreezeEvidence},
        sandbox_usage_evidence::MeasuredError,
    };

    assert!(matches!(
        measured_freeze_evidence(Ok(String::from("original"))),
        MeasuredFreezeEvidence::Frozen(stored) if stored == "original"
    ));
    assert!(matches!(
        measured_freeze_evidence::<()>(Err(MeasuredError::Attribution)),
        MeasuredFreezeEvidence::RejectedAttribution
    ));
    for error in [
        MeasuredError::Invalid,
        MeasuredError::Bounds,
        MeasuredError::Encoding,
    ] {
        assert!(matches!(
            measured_freeze_evidence::<()>(Err(error)),
            MeasuredFreezeEvidence::Invalid
        ));
    }
}

#[test]
fn manifest_admits_the_limit_and_refuses_one_more_encoded_byte() {
    use cma_usage::measured_freeze_rules::measured_manifest_size_admitted;

    assert!(measured_manifest_size_admitted(0));
    assert!(measured_manifest_size_admitted(4_194_304));
    assert!(!measured_manifest_size_admitted(4_194_305));
    assert!(!measured_manifest_size_admitted(usize::MAX));
}

#[test]
fn rejected_sample_hex_keeps_exact_bit_patterns() {
    use cma_usage::measured_freeze_rules::measured_sample_hex;

    assert_eq!(measured_sample_hex(0), "0000000000000000");
    assert_eq!(
        measured_sample_hex((-0.0_f64).to_bits()),
        "8000000000000000"
    );
    assert_eq!(
        measured_sample_hex(0x7ff8_0000_0000_000a),
        "7ff800000000000a"
    );
    assert_eq!(measured_sample_hex(u64::MAX), "ffffffffffffffff");
}

#[test]
fn rejected_sample_matrix_keeps_empty_rows_and_refuses_missing_values() {
    use cma_usage::measured_freeze_rules::{measured_rejected_sample_bits, RejectedSampleBits};

    let first = RejectedSampleBits {
        timestamp: 0xa,
        value: Some((-0.0_f64).to_bits()),
    };
    let second = RejectedSampleBits {
        timestamp: 0xc,
        value: Some(0xb),
    };
    assert_eq!(
        measured_rejected_sample_bits(&[vec![first, second], vec![]]).unwrap(),
        vec![
            vec![
                [
                    "000000000000000a".to_string(),
                    "8000000000000000".to_string()
                ],
                [
                    "000000000000000c".to_string(),
                    "000000000000000b".to_string()
                ],
            ],
            vec![],
        ],
    );
    assert!(measured_rejected_sample_bits(&[
        vec![RejectedSampleBits {
            timestamp: 0xa,
            value: Some(0xb),
        }],
        vec![RejectedSampleBits {
            timestamp: 0xc,
            value: None,
        }],
    ])
    .is_none());
}

#[cfg(feature = "reporting")]
mod publication;
