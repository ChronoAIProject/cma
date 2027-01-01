use cma_qualification::lifecycle_evidence::{
    validate_witness, Artifact, Authority, Digest, FaultIdentity, FaultKind, FaultObservation,
    FaultStatus, Lane, Observation, ObservationReceipt, ObservationWindow, Source, Stamp,
    TimestampNs, UnavailableReason, WitnessContext, WitnessError, WitnessExpectation, WitnessInput,
    WitnessKind, WitnessScope, WitnessValidation,
};

#[test]
fn scalar_wire_boundaries() {
    let zero = serde_json::from_str::<TimestampNs>(r#""0""#).unwrap();
    assert_eq!(zero.as_nanos(), 0);
    let largest = 999_999_999_999_999_999_999_999_999_999;
    assert_eq!(TimestampNs::new(largest).unwrap().as_nanos(), largest);
    assert!(TimestampNs::new(largest + 1).is_err());
    assert_eq!(
        serde_json::to_string(&TimestampNs::new(largest).unwrap()).unwrap(),
        r#""999999999999999999999999999999""#
    );
    for invalid in [
        r#""""#,
        r#""00""#,
        r#""+1""#,
        r#""1.0""#,
        "1",
        r#""1000000000000000000000000000000""#,
    ] {
        assert!(
            serde_json::from_str::<TimestampNs>(invalid).is_err(),
            "{invalid}"
        );
    }

    let encoded = "00af".repeat(16);
    let digest: Digest = serde_json::from_value(serde_json::json!(encoded)).unwrap();
    let mut bytes = [0u8; 32];
    for odd in bytes.iter_mut().skip(1).step_by(2) {
        *odd = 0xaf;
    }
    assert_eq!(digest, Digest(bytes));
    assert_eq!(serde_json::to_value(digest).unwrap(), encoded);
    for invalid in [
        "0".repeat(63),
        "0".repeat(65),
        "00aF".repeat(16),
        "é".repeat(32),
    ] {
        assert!(serde_json::from_value::<Digest>(serde_json::json!(invalid)).is_err());
    }
}

fn expectation() -> WitnessExpectation {
    WitnessExpectation {
        context: WitnessContext {
            scope: WitnessScope {
                candidate_sha: "0101010101010101010101010101010101010101".into(),
                run_id: "run-1".into(),
                manifest_sha256: Digest([1; 32]),
                lane: Lane::Local,
                row: "8.1-5".into(),
                case_id: "case-1".into(),
                sample_id: "sample-1".into(),
                subject_ref: "agent-1".into(),
                operation_ref: "stop-1".into(),
                request_digest: Digest([2; 32]),
                resource_digest: Digest([3; 32]),
                lineage_digest: None,
                effect_digest: None,
            },
            source: Source::QualificationHook,
            source_ref: "source".into(),
        },
        kind: WitnessKind::StopSchedule,
        authority: Some(Authority {
            owner_digest: Digest([4; 32]),
            epoch: 1,
            operation_fence: None,
            runtime_generation: None,
        }),
        clock_id: "test-clock".into(),
        artifact: Artifact {
            path: "observations/receipt.json".into(),
            sha256: Digest([5; 32]),
            locator: None,
        },
        fault: None,
        window: ObservationWindow {
            opened_at: TimestampNs::new(10).unwrap(),
            expires_at: TimestampNs::new(20).unwrap(),
        },
    }
}

fn unavailable(expected: &WitnessExpectation) -> WitnessValidation {
    validate_witness(
        expected,
        WitnessInput::Missing,
        TimestampNs::new(15).unwrap(),
    )
}

#[test]
fn authority_epoch_boundaries() {
    let mut expected = expectation();
    for (value, accepted) in [
        (0, false),
        (1, true),
        (9_007_199_254_740_991, true),
        (9_007_199_254_740_992, false),
    ] {
        expected.authority.as_mut().unwrap().epoch = value;
        let result = unavailable(&expected);
        if accepted {
            assert!(matches!(
                result,
                WitnessValidation::Unavailable(UnavailableReason::Missing)
            ));
        } else {
            assert!(matches!(
                result,
                WitnessValidation::Contradictory(WitnessError::InvalidExpectation)
            ));
        }
    }
}

#[test]
fn artifact_and_identifier_boundaries() {
    let mut expected = expectation();
    for path in ["_prefix/.data", "a/..keep", &"a".repeat(256)] {
        expected.artifact.path = path.into();
        assert!(matches!(
            unavailable(&expected),
            WitnessValidation::Unavailable(UnavailableReason::Missing)
        ));
    }
    for path in [
        "",
        "/a",
        "a//b",
        "a/.",
        "a/..",
        "a/../b",
        "a/",
        &"a".repeat(257),
    ] {
        expected.artifact.path = path.into();
        assert!(
            matches!(
                unavailable(&expected),
                WitnessValidation::Contradictory(WitnessError::InvalidExpectation)
            ),
            "{path}"
        );
    }
    expected.artifact.path = "observations/receipt.json".into();
    for locator in ["a", "a-._:b", &"x".repeat(128)] {
        expected.artifact.locator = Some(locator.into());
        assert!(matches!(
            unavailable(&expected),
            WitnessValidation::Unavailable(UnavailableReason::Missing)
        ));
    }
    for locator in ["", "_leading", "aé", "a/b", &"x".repeat(129)] {
        expected.artifact.locator = Some(locator.into());
        assert!(
            matches!(
                unavailable(&expected),
                WitnessValidation::Contradictory(WitnessError::InvalidExpectation)
            ),
            "{locator}"
        );
    }
}

fn stamp(utc: u128, uncertainty: u128, mono: Option<u128>) -> Stamp {
    Stamp {
        clock_id: "test-clock".into(),
        utc_unix_ns: TimestampNs::new(utc).unwrap(),
        uncertainty_ns: TimestampNs::new(uncertainty).unwrap(),
        mono_ns: mono.map(|ns| TimestampNs::new(ns).unwrap()),
    }
}

fn fault_receipt(expected: &mut WitnessExpectation) -> ObservationReceipt {
    expected.context.source = Source::Operator;
    expected.kind = WitnessKind::OperatorFault(FaultKind::RollingRestart);
    expected.fault = Some(FaultIdentity {
        fault_id: "fault-1".into(),
        scope_ref: "scope-1".into(),
        fixture_ref: "fixture-1".into(),
    });
    ObservationReceipt {
        context: expected.context.clone(),
        observed_at: stamp(12, 0, Some(2)),
        authority: expected.authority,
        observation: Observation::OperatorFault {
            fault: Box::new(FaultObservation {
                fault_id: "fault-1".into(),
                kind: FaultKind::RollingRestart,
                scope_ref: "scope-1".into(),
                fixture_ref: "fixture-1".into(),
                status: FaultStatus::Observed,
                outcome_code: Some("restart".into()),
                begin: stamp(10, 0, Some(1)),
                end: Some(stamp(15, 0, Some(3))),
            }),
        },
    }
}

fn verify_receipt(
    expected: &mut WitnessExpectation,
    receipt: &ObservationReceipt,
    now: u128,
) -> WitnessValidation {
    use sha2::{Digest as _, Sha256};
    let bytes = serde_json::to_vec(receipt).unwrap();
    expected.artifact.sha256 = Digest(Sha256::digest(&bytes).into());
    validate_witness(
        expected,
        WitnessInput::OperatorReceipt(&bytes),
        TimestampNs::new(now).unwrap(),
    )
}

#[test]
fn witness_time_bounds() {
    let mut expected = expectation();
    let mut receipt = fault_receipt(&mut expected);
    assert!(matches!(
        verify_receipt(&mut expected, &receipt, 15),
        WitnessValidation::Complete(_)
    ));
    assert!(matches!(
        verify_receipt(&mut expected, &receipt, 20),
        WitnessValidation::Unavailable(UnavailableReason::Expired)
    ));
    receipt.observed_at = stamp(10, 1, Some(2));
    assert!(matches!(
        verify_receipt(&mut expected, &receipt, 15),
        WitnessValidation::Unavailable(UnavailableReason::AmbiguousClock)
    ));
    receipt.observed_at = stamp(8, 1, Some(2));
    assert!(matches!(
        verify_receipt(&mut expected, &receipt, 15),
        WitnessValidation::Contradictory(WitnessError::InvalidTime)
    ));
    receipt.observed_at = stamp(12, 12, Some(2));
    assert!(matches!(
        verify_receipt(&mut expected, &receipt, 15),
        WitnessValidation::Contradictory(WitnessError::MalformedReceipt)
    ));
    expected.window.expires_at = expected.window.opened_at;
    assert!(matches!(
        verify_receipt(&mut expected, &receipt, 15),
        WitnessValidation::Contradictory(WitnessError::InvalidExpectation)
    ));
}

#[test]
fn fault_time_uses_same_clock_monotonic() {
    let mut expected = expectation();
    let mut receipt = fault_receipt(&mut expected);
    let Observation::OperatorFault { fault } = &mut receipt.observation else {
        panic!("expected a fault")
    };
    fault.begin.utc_unix_ns = TimestampNs::new(14).unwrap();
    assert!(matches!(
        verify_receipt(&mut expected, &receipt, 15),
        WitnessValidation::Complete(_)
    ));
    let Observation::OperatorFault { fault } = &mut receipt.observation else {
        panic!("expected a fault")
    };
    fault.begin.mono_ns = None;
    assert!(matches!(
        verify_receipt(&mut expected, &receipt, 15),
        WitnessValidation::Contradictory(WitnessError::InvalidTime)
    ));
}


#[test]
fn source_scope_and_receipt_limits() {
    assert_eq!(Source::QualificationHook.schema_source(), "runner");
    assert_eq!(Source::Operator.schema_source(), "operator");
    assert_eq!(Source::K8sOperator.schema_source(), "k8s_operator");
    let mut expected = expectation();
    for row in ["8.1-1A", "8.1-1B", "8.1-9", "8.2-4", "8.3-5"] {
        expected.context.scope.row = row.into();
        assert!(matches!(unavailable(&expected), WitnessValidation::Unavailable(UnavailableReason::Missing)));
    }
    for row in ["8.1-1", "8.1-1C", "8.1-10", "8.2-5", "8.3-6"] {
        expected.context.scope.row = row.into();
        assert!(matches!(unavailable(&expected), WitnessValidation::Contradictory(WitnessError::InvalidExpectation)));
    }
    expected.context.scope.row = "8.1-5".into();
    expected.context.source = Source::Operator;
    assert!(matches!(unavailable(&expected), WitnessValidation::Contradictory(WitnessError::InvalidExpectation)));
    let receipt = fault_receipt(&mut expected);
    let bytes = serde_json::to_vec(&receipt).unwrap();
    let mut padded = bytes.clone();
    padded.resize(8192, b' ');
    use sha2::{Digest as _, Sha256};
    expected.artifact.sha256 = Digest(Sha256::digest(&padded).into());
    let now = TimestampNs::new(15).unwrap();
    assert!(matches!(validate_witness(&expected, WitnessInput::OperatorReceipt(&padded), now), WitnessValidation::Complete(_)));
    padded.push(b' ');
    assert!(matches!(validate_witness(&expected, WitnessInput::OperatorReceipt(&padded), now), WitnessValidation::Contradictory(WitnessError::OversizedReceipt)));
    expected.fault = None;
    assert!(matches!(unavailable(&expected), WitnessValidation::Contradictory(WitnessError::InvalidExpectation)));
}
