use cma_runtime_wire::home_volume;
use cma_runtime_wire::runtime_ledger_maintenance::{
    LedgerBindingArtifactV1, LedgerBindingRefusal, LedgerBindingV1,
};

const BINDING: &str = r#"{"format":"runtime-ledger-binding-v1","sandbox_id":"s","home_identity":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","generation":1,"boot_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","roots_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","source_format":"v1","archive_id":"00000000-0000-0000-0000-00000000000a","maintenance_id":"m","maintenance_epoch":1,"sandbox_revision":1,"candidate_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","recovery_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","exclusion_receipt_sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#;

#[test]
fn volume_identifier_keeps_byte_limit_and_unicode_edges() {
    for accepted in ["x", "a b", "é", &"é".repeat(128), &"x".repeat(256)] {
        assert!(home_volume::identifier(accepted), "{accepted:?}");
    }
    for refused in [
        "",
        " x",
        "x ",
        "\u{a0}x",
        "x\u{2000}",
        "x\u{1f}y",
        "x\u{7f}y",
        "x\u{9f}y",
        &"é".repeat(129),
        &"x".repeat(257),
    ] {
        assert!(!home_volume::identifier(refused), "{refused:?}");
    }
}

#[test]
fn ledger_uuid_keeps_only_the_canonical_non_nil_form() {
    let binding: LedgerBindingV1 = serde_json::from_slice(BINDING.as_bytes()).unwrap();
    assert_eq!(binding.validate(), Ok(()));
    for invalid in [
        "00000000-0000-0000-0000-000000000000",
        "00000000-0000-0000-0000-00000000000A",
        "0000000000000000000000000000000a",
        "{00000000-0000-0000-0000-00000000000a}",
        "00000000-0000-00000000-0000-0000000a",
        "00000000-0000-0000-0000-00000000000g",
    ] {
        let bytes = BINDING.replace("00000000-0000-0000-0000-00000000000a", invalid);
        assert!(serde_json::from_slice::<LedgerBindingV1>(bytes.as_bytes()).is_err());
        let rejected = LedgerBindingV1 {
            archive_id: invalid.into(),
            ..binding.clone()
        };
        assert!(rejected.validate().is_err());
    }
}

#[test]
fn ledger_invalid_evidence_precedes_binding_change() {
    let original: LedgerBindingV1 = serde_json::from_str(BINDING).unwrap();
    let changed = LedgerBindingV1 {
        generation: 2,
        ..original.clone()
    };
    let invalid = LedgerBindingV1 {
        generation: 0,
        ..changed.clone()
    };
    assert_eq!(original.validate_for(&original), Ok(()));
    let changed_source = serde_json::from_str(
        &BINDING.replace(r#""source_format":"v1""#, r#""source_format":"v2""#),
    )
    .unwrap();
    assert_eq!(
        original.validate_for(&changed_source),
        Err(LedgerBindingRefusal::BindingChanged),
    );
    assert_eq!(
        original.validate_for(&changed),
        Err(LedgerBindingRefusal::BindingChanged)
    );
    assert_eq!(
        original.validate_for(&invalid),
        Err(LedgerBindingRefusal::InvalidEvidence)
    );
    assert_eq!(
        invalid.validate_for(&original),
        Err(LedgerBindingRefusal::InvalidEvidence)
    );
}

#[test]
fn ledger_binding_byte_and_numeric_boundaries() {
    let largest = BINDING.replace("\"generation\":1", "\"generation\":18446744073709551615");
    let binding: LedgerBindingV1 = serde_json::from_str(&largest).unwrap();
    assert_eq!(binding.generation, u64::MAX);
    for (field, replacement, expected) in [
        (
            "\"generation\":1",
            "\"generation\":0",
            "ledger revision must be positive",
        ),
        (
            "runtime-ledger-binding-v1",
            "runtime-ledger-binding-v2",
            "invalid ledger binding field",
        ),
    ] {
        let error = serde_json::from_str::<LedgerBindingV1>(&BINDING.replace(field, replacement))
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }

    let mut exactly = BINDING.as_bytes().to_vec();
    exactly.resize(8192, b' ');
    let artifact = LedgerBindingArtifactV1::parse(&exactly).unwrap();
    assert_eq!(artifact.original_bytes(), exactly);
    exactly.push(b' ');
    assert!(matches!(
        LedgerBindingArtifactV1::parse(&exactly),
        Err(LedgerBindingRefusal::Oversized)
    ));
    assert!(matches!(
        LedgerBindingArtifactV1::parse(b"{}"),
        Err(LedgerBindingRefusal::InvalidEvidence)
    ));
}

#[test]
fn public_uuid_validator_requires_the_original_non_nil_spelling() {
    use cma_runtime_wire::canonical_uuid;

    assert!(canonical_uuid("00000000-0000-0000-0000-00000000000a"));
    assert!(canonical_uuid("10000000-0000-0000-0000-000000000000"));
    for invalid in [
        "00000000-0000-0000-0000-000000000000",
        "00000000-0000-0000-0000-00000000000A",
        "0000000000000000000000000000000a",
        "00000000-0000-0000-0000-00000000000a ",
        "00000000_0000-0000-0000-00000000000a",
        "00000000-0000-0000-0000-0000000000é",
    ] {
        assert!(!canonical_uuid(invalid), "{invalid}");
    }
}
