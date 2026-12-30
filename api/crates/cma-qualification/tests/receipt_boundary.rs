use cma_qualification::lifecycle_evidence::{
    validate_witness, Artifact, Digest, FaultIdentity, FaultKind, ObservationReceipt,
    ObservationWindow, TimestampNs, UnavailableReason, WitnessError, WitnessExpectation,
    WitnessInput, WitnessKind, WitnessValidation,
};
use sha2::{Digest as _, Sha256};

const RECEIPT: &str = r#"{
  "context": {
    "scope": {
      "candidate_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
      "run_id": "run-1",
      "manifest_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
      "lane": "local-cma-v2",
      "row": "8.1-5",
      "case_id": "case-1",
      "sample_id": "sample-1",
      "subject_ref": "subject-1",
      "operation_ref": "operation-1",
      "request_digest": "2222222222222222222222222222222222222222222222222222222222222222",
      "resource_digest": "3333333333333333333333333333333333333333333333333333333333333333",
      "lineage_digest": null,
      "effect_digest": null
    },
    "source": "operator",
    "source_ref": "observer-1"
  },
  "observed_at": {"clock_id":"clock-1","utc_unix_ns":"20","mono_ns":null,"uncertainty_ns":"0"},
  "authority": null,
  "observation": {
    "kind": "operator_fault",
    "fault": {
      "fault_id": "fault-1",
      "kind": "provider_finality_observation",
      "scope_ref": "scope-1",
      "fixture_ref": "fixture-1",
      "status": "observed",
      "outcome_code": "confirmed",
      "begin": {"clock_id":"clock-1","utc_unix_ns":"10","mono_ns":null,"uncertainty_ns":"0"},
      "end": {"clock_id":"clock-1","utc_unix_ns":"30","mono_ns":null,"uncertainty_ns":"0"}
    }
  }
}"#;

fn ns(n: u128) -> TimestampNs {
    TimestampNs::new(n).unwrap()
}

fn expectation(bytes: &[u8]) -> WitnessExpectation {
    let receipt: ObservationReceipt = serde_json::from_str(RECEIPT).unwrap();
    WitnessExpectation {
        context: receipt.context,
        kind: WitnessKind::OperatorFault(FaultKind::ProviderFinalityObservation),
        authority: None,
        clock_id: "clock-1".into(),
        artifact: Artifact {
            path: "receipts/example.json".into(),
            sha256: Digest(Sha256::digest(bytes).into()),
            locator: Some("receipt-1".into()),
        },
        window: ObservationWindow {
            opened_at: ns(10),
            expires_at: ns(50),
        },
        fault: Some(FaultIdentity {
            fault_id: "fault-1".into(),
            scope_ref: "scope-1".into(),
            fixture_ref: "fixture-1".into(),
        }),
    }
}

#[test]
fn accepts_receipt_at_byte_limit_and_refuses_size_before_decoding() {
    let mut bytes = RECEIPT.as_bytes().to_vec();
    bytes.resize(8192, b' ');
    let expected = expectation(&bytes);
    let WitnessValidation::Complete(receipt) =
        validate_witness(&expected, WitnessInput::OperatorReceipt(&bytes), ns(30))
    else {
        panic!("a complete receipt at the inclusive size and time boundaries must be accepted");
    };
    assert_eq!(receipt.receipt().observed_at.utc_unix_ns.as_nanos(), 20);
    assert_eq!(receipt.artifact().path, "receipts/example.json");
    bytes.push(b' ');
    assert_eq!(
        validate_witness(&expected, WitnessInput::OperatorReceipt(&bytes), ns(30)),
        WitnessValidation::Contradictory(WitnessError::OversizedReceipt)
    );
}

#[test]
fn scope_refusal_precedes_hash_refusal_and_unordered_fault_is_rejected() {
    let changed = RECEIPT.replace("subject-1", "subject-2");
    let expected = expectation(RECEIPT.as_bytes());
    assert_eq!(
        validate_witness(
            &expected,
            WitnessInput::OperatorReceipt(changed.as_bytes()),
            ns(40)
        ),
        WitnessValidation::Contradictory(WitnessError::ScopeMismatch)
    );

    let reordered = RECEIPT.replace(r#""utc_unix_ns":"10""#, r#""utc_unix_ns":"21""#);
    let expected = expectation(reordered.as_bytes());
    assert_eq!(
        validate_witness(
            &expected,
            WitnessInput::OperatorReceipt(reordered.as_bytes()),
            ns(40)
        ),
        WitnessValidation::Contradictory(WitnessError::InvalidTime)
    );
    assert_eq!(
        validate_witness(
            &expected,
            WitnessInput::OperatorReceipt(reordered.as_bytes()),
            ns(50)
        ),
        WitnessValidation::Unavailable(UnavailableReason::Expired)
    );
}

#[test]
fn fault_interval_distinguishes_an_overlapping_end_from_an_outside_end() {
    for (end, uncertainty, expected_result) in [
        (
            30,
            1,
            WitnessValidation::Unavailable(UnavailableReason::AmbiguousClock),
        ),
        (
            31,
            0,
            WitnessValidation::Contradictory(WitnessError::InvalidTime),
        ),
    ] {
        let bytes = RECEIPT.replace(
            r#""utc_unix_ns":"30","mono_ns":null,"uncertainty_ns":"0""#,
            &format!(r#""utc_unix_ns":"{end}","mono_ns":null,"uncertainty_ns":"{uncertainty}""#),
        );
        assert_eq!(
            validate_witness(
                &expectation(bytes.as_bytes()),
                WitnessInput::OperatorReceipt(bytes.as_bytes()),
                ns(30),
            ),
            expected_result,
        );
    }
}

#[test]
fn receipt_identifiers_accept_only_the_bounded_ascii_grammar() {
    let longest = format!("R{}_-.:3", "z".repeat(122));
    let bytes = RECEIPT.replace("observer-1", &longest);
    let mut expected = expectation(bytes.as_bytes());
    expected.context.source_ref = longest;
    let accepted = validate_witness(
        &expected,
        WitnessInput::OperatorReceipt(bytes.as_bytes()),
        ns(30),
    );
    assert!(matches!(accepted, WitnessValidation::Complete(_)));

    for rejected in [
        "_observer".into(),
        "observér".into(),
        "x".repeat(129),
        String::new(),
    ] {
        let bytes = RECEIPT.replace("observer-1", &rejected);
        assert_eq!(
            validate_witness(
                &expectation(bytes.as_bytes()),
                WitnessInput::OperatorReceipt(bytes.as_bytes()),
                ns(30),
            ),
            WitnessValidation::Contradictory(WitnessError::MalformedReceipt),
        );
    }
}

#[test]
fn receipt_timestamp_constructor_and_deserializer_agree_at_the_upper_bound() {
    let last = 999_999_999_999_999_999_999_999_999_999u128;
    assert_eq!(TimestampNs::new(last).unwrap().as_nanos(), last);
    assert!(TimestampNs::new(last + 1).is_err());
    assert_eq!(
        serde_json::from_str::<TimestampNs>(r#""999999999999999999999999999999""#)
            .unwrap()
            .as_nanos(),
        last
    );
    assert!(serde_json::from_str::<TimestampNs>(r#""1000000000000000000000000000000""#).is_err());
}
