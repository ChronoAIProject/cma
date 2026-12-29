use super::*;
use crate::{
    registry::CaptureBinding,
    scope::{QualificationCheckpoint, QualificationScope},
    Registry,
};
use layer2_core::qualification::{
    ControlCheckpoint, ControlContext, ControlOperation, ControlSchedule, ScheduleEffect,
};
use std::time::Duration;

const CANDIDATE: &str = "0123456789012345678901234567890123456789";
const OTHER: &str = "abcdef0123456789012345678901234567890123";

fn ns(value: u128) -> TimestampNs {
    TimestampNs::new(value).unwrap()
}

fn stamp(value: u128) -> Stamp {
    Stamp {
        clock_id: "clock-1".into(),
        utc_unix_ns: ns(value),
        mono_ns: Some(ns(value)),
        uncertainty_ns: ns(0),
    }
}

fn context(source: Source) -> WitnessContext {
    WitnessContext {
        scope: WitnessScope {
            candidate_sha: CANDIDATE.into(),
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
        source,
        source_ref: "process-1".into(),
    }
}

fn expected(
    context: WitnessContext,
    kind: WitnessKind,
    authority: Option<Authority>,
    bytes: &[u8],
) -> WitnessExpectation {
    WitnessExpectation {
        context,
        kind,
        authority,
        clock_id: "clock-1".into(),
        artifact: Artifact {
            path: "observations/receipt.json".into(),
            sha256: Digest(Sha256::digest(bytes).into()),
            locator: Some("receipt-1".into()),
        },
        window: ObservationWindow {
            opened_at: ns(10),
            expires_at: ns(80),
        },
        fault: match kind {
            WitnessKind::OperatorFault(_) => Some(FaultIdentity {
                fault_id: "fault-1".into(),
                scope_ref: "scope-1".into(),
                fixture_ref: "fixture-1".into(),
            }),
            _ => None,
        },
    }
}

fn stop(candidate: &str) -> QualificationObservation {
    let request = ControlContext::from_digests([2; 32], [3; 32]);
    QualificationScope::new(
        candidate,
        candidate,
        request,
        QualificationCheckpoint::Control(ControlOperation::Stop),
    )
    .unwrap()
    .observe_schedule(
        ControlOperation::Stop,
        request,
        ControlSchedule {
            agent_revision: 7,
            effect: ScheduleEffect::Scheduled,
        },
        None,
    )
    .unwrap()
}

fn operator_receipt() -> ObservationReceipt {
    let mut context = context(Source::Operator);
    context.scope.lineage_digest = Some(Digest([4; 32]));
    context.scope.effect_digest = Some(Digest([6; 32]));
    ObservationReceipt {
        context,
        observed_at: stamp(35),
        authority: Some(Authority {
            owner_digest: Digest([5; 32]),
            epoch: 12,
            operation_fence: Some(43),
            runtime_generation: Some(6),
        }),
        observation: Observation::OperatorFault {
            fault: Box::new(FaultObservation {
                fault_id: "fault-1".into(),
                kind: FaultKind::ProviderFinalityObservation,
                scope_ref: "scope-1".into(),
                fixture_ref: "fixture-1".into(),
                status: FaultStatus::Observed,
                outcome_code: Some("confirmed".into()),
                begin: stamp(30),
                end: Some(stamp(40)),
            }),
        },
    }
}

#[test]
fn qualification_witness_rejects_mismatched_candidate_and_scope() {
    let ctx = context(Source::QualificationHook);
    let at = stamp(35);
    let observed = stop(CANDIDATE);
    let bytes = normalize_hook_observation(&ctx, &observed, &at).unwrap();
    let mut expected = expected(ctx, WitnessKind::StopSchedule, None, &bytes);
    assert_eq!(
        validate_witness(
            &expected,
            WitnessInput::Hook {
                observation: &stop(OTHER),
                observed_at: &at,
            },
            ns(50)
        ),
        WitnessValidation::Contradictory(WitnessError::CandidateMismatch)
    );
    expected.context.scope.request_digest = Digest([9; 32]);
    assert_eq!(
        validate_witness(
            &expected,
            WitnessInput::Hook {
                observation: &observed,
                observed_at: &at,
            },
            ns(50)
        ),
        WitnessValidation::Contradictory(WitnessError::ScopeMismatch)
    );

    let receipt = operator_receipt();
    let bytes = serde_json::to_vec(&receipt).unwrap();
    let mut expected = self::expected(
        receipt.context.clone(),
        receipt.observation.kind(),
        receipt.authority,
        &bytes,
    );
    expected.context.scope.case_id = "case-2".into();
    assert_eq!(
        validate_witness(&expected, WitnessInput::OperatorReceipt(&bytes), ns(50)),
        WitnessValidation::Contradictory(WitnessError::ScopeMismatch)
    );
}

#[test]
fn qualification_witness_preserves_complete_authority_and_effect_identity() {
    let receipt = operator_receipt();
    let bytes = serde_json::to_vec(&receipt).unwrap();
    let mut expected = expected(
        receipt.context.clone(),
        receipt.observation.kind(),
        receipt.authority,
        &bytes,
    );
    let complete = validate_witness(&expected, WitnessInput::OperatorReceipt(&bytes), ns(50));
    let WitnessValidation::Complete(qualified) = complete else {
        panic!("qualified operator receipt expected: {complete:?}");
    };
    assert_eq!(qualified.receipt(), &receipt);
    assert_eq!(qualified.artifact(), &expected.artifact);
    expected.context.scope.effect_digest = Some(Digest([11; 32]));
    assert_eq!(
        validate_witness(&expected, WitnessInput::OperatorReceipt(&bytes), ns(50)),
        WitnessValidation::Contradictory(WitnessError::ScopeMismatch)
    );
    expected.context.scope.effect_digest = receipt.context.scope.effect_digest;
    expected.authority.as_mut().unwrap().operation_fence = Some(42);
    assert_eq!(
        validate_witness(&expected, WitnessInput::OperatorReceipt(&bytes), ns(50)),
        WitnessValidation::Contradictory(WitnessError::AuthorityMismatch)
    );
}

#[test]
fn qualification_witness_missing_observation_is_unavailable() {
    let mut receipt = operator_receipt();
    let Observation::OperatorFault { fault } = &mut receipt.observation else {
        unreachable!();
    };
    fault.status = FaultStatus::NotReached;
    fault.outcome_code = Some("observer_saw_refusal".into());
    let bytes = serde_json::to_vec(&receipt).unwrap();
    let expected = expected(
        receipt.context.clone(),
        receipt.observation.kind(),
        receipt.authority,
        &bytes,
    );
    assert_eq!(
        validate_witness(&expected, WitnessInput::Missing, ns(50)),
        WitnessValidation::Unavailable(UnavailableReason::Missing)
    );
    let result = validate_witness(&expected, WitnessInput::OperatorReceipt(&bytes), ns(50));
    let WitnessValidation::Complete(qualified) = result else {
        panic!("source observed a failure: {result:?}");
    };
    assert!(qualified.receipt().observation.observed_failure());
}

#[tokio::test(start_paused = true)]
async fn qualification_witness_validates_expiry_and_disconnect_cleanup() {
    let registry = Registry::default();
    let request = ControlContext::from_digests([2; 32], [3; 32]);
    let lifetime = Duration::from_secs(1);
    let checkpoint = QualificationCheckpoint::Control(ControlOperation::Stop);
    let plan_digest = Digest([4; 32]);
    let binding = CaptureBinding {
        scope: QualificationScope::new(CANDIDATE, CANDIDATE, request, checkpoint).unwrap(),
        checkpoint,
        plan_digest,
        owner_digest: None,
    };
    let mut arm = registry
        .arm_control(request, lifetime, None, Some(binding))
        .unwrap();
    let schedule = ControlSchedule {
        agent_revision: 7,
        effect: ScheduleEffect::Scheduled,
    };
    let handler = tokio::spawn({
        let registry = registry.clone();
        async move {
            registry
                .after_durable_schedule(ControlOperation::Stop, request, schedule, None)
                .await
        }
    });
    let mut arrival = arm.reached().await.unwrap();
    assert_eq!(arrival.schedule, schedule);
    assert!(!handler.is_finished());
    // The private transport owns the arm and drops it on disconnect.
    drop(arm);
    handler.await.unwrap();
    let mut expired = registry.arm(request, lifetime).unwrap();
    tokio::time::advance(lifetime).await;
    assert!(expired.reached().await.is_none());
    registry.after_schedule(request, schedule).await;
    assert!(registry.arm(request, lifetime).is_ok());

    let ctx = context(Source::QualificationHook);
    let at = stamp(35);
    let observed = arrival.qualification_observation().unwrap().clone();
    arrival.schedule.agent_revision = 99;
    assert_eq!(arrival.qualification_observation(), Some(&observed));
    let bytes = normalize_private_observation(&ctx, &observed, &at).unwrap();
    let expected = expected(ctx, WitnessKind::StopSchedule, None, &bytes);
    let input = || WitnessInput::PrivateObserver {
        observation: &observed,
        plan_digest,
        observed_at: &at,
    };
    assert!(matches!(
        validate_witness(&expected, input(), ns(79)),
        WitnessValidation::Complete(_)
    ));
    assert_eq!(
        validate_witness(
            &expected,
            WitnessInput::PrivateObserver {
                observation: &observed,
                plan_digest: Digest([7; 32]),
                observed_at: &at,
            },
            ns(79)
        ),
        WitnessValidation::Contradictory(WitnessError::PlanMismatch)
    );
    assert_eq!(
        validate_witness(&expected, input(), ns(80)),
        WitnessValidation::Unavailable(UnavailableReason::Expired)
    );
}

#[test]
fn qualification_witness_rejects_malformed_or_ambiguous_input() {
    let receipt = operator_receipt();
    let bytes = serde_json::to_vec(&receipt).unwrap();
    let mut expected = expected(
        receipt.context.clone(),
        receipt.observation.kind(),
        receipt.authority,
        &bytes,
    );
    for malformed in [
        br#"{"context":null,"context":null}"#.as_slice(),
        br#"{"unexpected":"field"}"#.as_slice(),
        b"".as_slice(),
    ] {
        assert_eq!(
            validate_witness(&expected, WitnessInput::OperatorReceipt(malformed), ns(50)),
            WitnessValidation::Contradictory(WitnessError::MalformedReceipt)
        );
    }
    let encoded = String::from_utf8(bytes.clone()).unwrap();
    let duplicate = encoded.replacen(
        r#""candidate_sha":"#,
        r#""candidate_sha":"0123456789012345678901234567890123456789","candidate_sha":"#,
        1,
    );
    assert_eq!(
        validate_witness(
            &expected,
            WitnessInput::OperatorReceipt(duplicate.as_bytes()),
            ns(50)
        ),
        WitnessValidation::Contradictory(WitnessError::MalformedReceipt)
    );
    assert_eq!(
        validate_witness(
            &expected,
            WitnessInput::OperatorReceipt(&[b' '; MAX_RECEIPT_BYTES + 1]),
            ns(50)
        ),
        WitnessValidation::Contradictory(WitnessError::OversizedReceipt)
    );
    expected.artifact.sha256 = Digest([9; 32]);
    assert_eq!(
        validate_witness(&expected, WitnessInput::OperatorReceipt(&bytes), ns(50)),
        WitnessValidation::Contradictory(WitnessError::ArtifactMismatch)
    );

    let mut ambiguous = receipt;
    ambiguous.observed_at.uncertainty_ns = ns(16);
    let bytes = serde_json::to_vec(&ambiguous).unwrap();
    expected.artifact.sha256 = Digest(Sha256::digest(&bytes).into());
    assert_eq!(
        validate_witness(&expected, WitnessInput::OperatorReceipt(&bytes), ns(50)),
        WitnessValidation::Unavailable(UnavailableReason::AmbiguousClock)
    );
}

#[test]
fn qualification_witness_refuses_unobserved_lineage_and_other_source() {
    let at = stamp(35);
    let observed = stop(CANDIDATE);
    let mut context = context(Source::QualificationHook);
    context.scope.lineage_digest = Some(Digest([6; 32]));
    assert_eq!(
        normalize_hook_observation(&context, &observed, &at),
        Err(WitnessError::ScopeMismatch)
    );
    context.source = Source::Operator;
    assert_eq!(
        normalize_hook_observation(&context, &observed, &at),
        Err(WitnessError::SourceMismatch)
    );
}
