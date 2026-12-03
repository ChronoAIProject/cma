//! Project independently pinned qualification receipts into the common evidence schema.
#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "operator receipt intake is not yet wired into qualify"
    )
)]
use super::{
    evidence::{decode, validate_stamp, Error, Result},
    types::*,
};
use cma_qualification::lifecycle_evidence as qualification;
use qualification::{QualifiedWitness, WitnessValidation};

pub use qualification::{
    TimestampNs, UnavailableReason, WitnessError, WitnessExpectation, WitnessInput,
};

#[cfg_attr(test, expect(dead_code, reason = "tests assert the outcome kind only"))]
#[derive(Debug)]
pub enum OperatorObservation {
    Complete(Box<ObservedReceipt>),
    Contradictory(WitnessError),
    Unavailable(UnavailableReason),
}

#[cfg_attr(test, expect(dead_code, reason = "tests assert the outcome kind only"))]
#[derive(Debug)]
pub struct ObservedReceipt {
    pub qualified: Box<QualifiedWitness>,
    pub event: Event,
}

/// Consume a scoped observation through the qualification crate's independent
/// validation contract. The expected digest and observation window are supplied
/// by authorized intake and never derived from the receipt being validated.
pub fn observe_operator_receipt(
    expected: &WitnessExpectation,
    input: WitnessInput<'_>,
    now: TimestampNs,
    clocks: &[Clock],
) -> Result<OperatorObservation> {
    if let WitnessInput::OperatorReceipt(bytes) = &input {
        if bytes.len() > qualification::MAX_RECEIPT_BYTES {
            return Ok(OperatorObservation::Contradictory(
                WitnessError::OversizedReceipt,
            ));
        }
        if decode::<serde_json::Value>(bytes).is_err() {
            return Ok(OperatorObservation::Contradictory(
                WitnessError::MalformedReceipt,
            ));
        }
    }
    Ok(
        match qualification::validate_witness(expected, input, now) {
            WitnessValidation::Complete(qualified) => {
                let event = project(&qualified, clocks)?;
                OperatorObservation::Complete(Box::new(ObservedReceipt { qualified, event }))
            }
            WitnessValidation::Contradictory(error) => OperatorObservation::Contradictory(error),
            WitnessValidation::Unavailable(reason) => OperatorObservation::Unavailable(reason),
        },
    )
}

fn project(qualified: &QualifiedWitness, clocks: &[Clock]) -> Result<Event> {
    let receipt = qualified.receipt();
    let stamp = &receipt.observed_at;
    let utc = time::OffsetDateTime::from_unix_timestamp_nanos(stamp.utc_unix_ns.as_nanos() as i128)
        .map_err(|_| Error::Invalid("receipt UTC"))?
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| Error::Invalid("receipt UTC"))?;
    let at = Stamp {
        clock_id: Id::new(&stamp.clock_id).map_err(|_| Error::Invalid("receipt clock"))?,
        utc: Utc::new(utc).map_err(|_| Error::Invalid("receipt UTC"))?,
        mono_ns: stamp
            .mono_ns
            .map(|value| Ns::new(value.as_nanos()))
            .transpose()
            .map_err(|_| Error::Invalid("receipt monotonic time"))?,
        uncertainty_ns: Ns::new(stamp.uncertainty_ns.as_nanos())
            .map_err(|_| Error::Invalid("receipt uncertainty"))?,
    };
    validate_stamp(&at, clocks)?;
    let clock = clocks
        .iter()
        .find(|clock| clock.id == at.clock_id)
        .ok_or(Error::Invalid("receipt clock"))?;
    let source = match receipt.context.source {
        qualification::Source::QualificationHook => Source::Runner,
        qualification::Source::Operator => Source::Operator,
        qualification::Source::K8sOperator => Source::K8sOperator,
    };
    let source_ref =
        Id::new(&receipt.context.source_ref).map_err(|_| Error::Invalid("receipt source"))?;
    if clock.source != source || clock.incarnation_ref != source_ref {
        return Err(Error::Invalid("receipt source clock"));
    }
    let artifact = qualified.artifact();
    let artifact = Artifact {
        path: artifact.path.clone(),
        sha256: Sha::new(String::from(artifact.sha256))
            .map_err(|_| Error::Invalid("receipt digest"))?,
        locator: artifact
            .locator
            .as_ref()
            .map(Id::new)
            .transpose()
            .map_err(|_| Error::Invalid("receipt locator"))?,
    };
    Ok(Event {
        at: at.clone(),
        witness: Witness {
            source,
            source_ref,
            at,
            artifact,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use qualification::{
        FaultIdentity, FaultKind, FaultObservation, FaultStatus, Observation, ObservationReceipt,
        ObservationWindow, WitnessContext, WitnessKind, WitnessScope,
    };
    use sha2::{Digest, Sha256};

    #[test]
    fn receipt_provenance_and_coverage_are_checked() {
        let base = 1_767_225_600_000_000_000u128;
        let ns = |offset| TimestampNs::new(base + offset).unwrap();
        let stamp = |offset| qualification::Stamp {
            clock_id: "operator".into(),
            utc_unix_ns: ns(offset),
            mono_ns: Some(TimestampNs::new(offset).unwrap()),
            uncertainty_ns: TimestampNs::new(1).unwrap(),
        };
        let context = WitnessContext {
            scope: WitnessScope {
                candidate_sha: "a".repeat(40),
                run_id: "run".into(),
                manifest_sha256: qualification::Digest([1; 32]),
                lane: qualification::Lane::Local,
                row: "8.1-1A".into(),
                case_id: "case".into(),
                sample_id: "sample".into(),
                subject_ref: "subject".into(),
                operation_ref: "operation".into(),
                request_digest: qualification::Digest([2; 32]),
                resource_digest: qualification::Digest([3; 32]),
                lineage_digest: None,
                effect_digest: None,
            },
            source: qualification::Source::Operator,
            source_ref: "operator".into(),
        };
        let mut receipt = ObservationReceipt {
            context: context.clone(),
            observed_at: stamp(20),
            authority: None,
            observation: Observation::OperatorFault {
                fault: Box::new(FaultObservation {
                    fault_id: "fault".into(),
                    kind: FaultKind::ProviderFinalityObservation,
                    scope_ref: "scope".into(),
                    fixture_ref: "fixture".into(),
                    status: FaultStatus::Observed,
                    outcome_code: Some("confirmed".into()),
                    begin: stamp(10),
                    end: Some(stamp(30)),
                }),
            },
        };
        let bytes = serde_json::to_vec(&receipt).unwrap();
        let mut expected = WitnessExpectation {
            context,
            kind: WitnessKind::OperatorFault(FaultKind::ProviderFinalityObservation),
            authority: None,
            clock_id: "operator".into(),
            artifact: qualification::Artifact {
                path: "artifacts/receipt.json".into(),
                sha256: qualification::Digest(Sha256::digest(&bytes).into()),
                locator: Some("receipt".into()),
            },
            window: ObservationWindow {
                opened_at: ns(0),
                expires_at: ns(100),
            },
            fault: Some(FaultIdentity {
                fault_id: "fault".into(),
                scope_ref: "scope".into(),
                fixture_ref: "fixture".into(),
            }),
        };
        let clocks = [crate::alv2::evidence::tests::clock(
            "operator",
            Source::Operator,
        )];
        let observed = observe_operator_receipt(
            &expected,
            WitnessInput::OperatorReceipt(&bytes),
            ns(40),
            &clocks,
        )
        .unwrap();
        assert!(matches!(observed, OperatorObservation::Complete(_)));
        receipt.context.scope.subject_ref = "another".into();
        let wrong = serde_json::to_vec(&receipt).unwrap();
        expected.artifact.sha256 = qualification::Digest(Sha256::digest(&wrong).into());
        assert!(matches!(
            observe_operator_receipt(
                &expected,
                WitnessInput::OperatorReceipt(&wrong),
                ns(40),
                &clocks
            )
            .unwrap(),
            OperatorObservation::Contradictory(WitnessError::ScopeMismatch)
        ));
        assert!(matches!(
            observe_operator_receipt(&expected, WitnessInput::Missing, ns(40), &clocks).unwrap(),
            OperatorObservation::Unavailable(_)
        ));
    }
}
