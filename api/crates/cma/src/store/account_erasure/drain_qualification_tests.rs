#[test]
fn drain_digest_cannot_be_zero() {
    use super::drain_qualification::has_drain_evidence;

    assert!(!has_drain_evidence(&[0; 32]));
    let mut last = [0; 32];
    last[31] = 1;
    assert!(has_drain_evidence(&last));
}

#[test]
fn worker_requires_a_fresh_qualified_lifetime() {
    use super::drain_qualification::{worker_drain_bound, TransactionDrainQualification};

    let qualified = TransactionDrainQualification::fixture();
    assert_eq!(
        worker_drain_bound(qualified, None, 86_401),
        Err("transaction_lifetime_unobservable")
    );
    assert_eq!(
        worker_drain_bound(qualified, Some(0), 0),
        Err("transaction_lifetime_exceeds_qualification")
    );
    assert_eq!(
        worker_drain_bound(qualified, Some(61), 120),
        Err("transaction_lifetime_exceeds_qualification")
    );
    assert_eq!(
        worker_drain_bound(qualified, Some(60), 86_401),
        Err("transaction_lifetime_exceeds_qualification")
    );
    assert_eq!(worker_drain_bound(qualified, Some(60), 0), Ok(120));
    assert_eq!(worker_drain_bound(qualified, Some(60), 240), Ok(240));
}

#[test]
fn drain_base_limits_refuse_in_order() {
    use super::drain_qualification::{
        DrainQualificationError as Refusal, TransactionDrainQualification as Qualification,
    };

    assert_eq!(
        Qualification::from_verified_limits([0; 32], 0, u64::MAX),
        Err(Refusal::Required)
    );
    assert_eq!(
        Qualification::from_verified_limits([1; 32], 3601, 0),
        Err(Refusal::QualifiedLifetime)
    );
    assert_eq!(
        Qualification::from_verified_limits([1; 32], 60, 59),
        Err(Refusal::QualifiedFinality)
    );
    assert_eq!(
        Qualification::from_verified_limits([1; 32], 60, 86401),
        Err(Refusal::QualifiedFinality)
    );
    let first = Qualification::from_verified_limits([1; 32], 1, 1).unwrap();
    assert_eq!(first.seconds(None, 0), Ok(1));
    let last = Qualification::from_verified_limits([1; 32], 3600, 86_400).unwrap();
    assert_eq!(last.seconds(Some(3600), 0), Ok(86_400));
}

#[test]
fn drain_optional_authorities_are_independent() {
    use super::drain_qualification::{
        DrainQualificationError as Refusal, TransactionDrainQualification as Qualification,
    };

    let base = Qualification::from_verified_limits([1; 32], 60, 120).unwrap();
    assert!(!base.allows_execution_erasure() && !base.allows_sandbox_claims());
    assert_eq!(
        base.with_execution_erasure([0; 32]),
        Err(Refusal::ExecutionEvidenceRequired)
    );
    assert_eq!(
        base.with_sandbox_claims([0; 32]),
        Err(Refusal::SandboxEvidenceRequired)
    );
    let execution = base.with_execution_erasure([2; 32]).unwrap();
    let sandbox = base.with_sandbox_claims([3; 32]).unwrap();
    assert!(execution.allows_execution_erasure() && !execution.allows_sandbox_claims());
    assert!(sandbox.allows_sandbox_claims() && !sandbox.allows_execution_erasure());
    let both = execution.with_sandbox_claims([3; 32]).unwrap();
    assert_eq!(both, sandbox.with_execution_erasure([2; 32]).unwrap());
    assert_eq!(
        format!("{both:?}"),
        format!(
            "TransactionDrainQualification {{ evidence_digest: {:?}, maximum_lifetime_seconds: 60, finality_bound_seconds: 120, execution_erasure_evidence: Some({:?}), sandbox_claim_evidence: Some({:?}) }}",
            [1; 32], [2; 32], [3; 32],
        )
    );
}

#[test]
fn drain_duration_checks_live_bound_before_minimum() {
    use super::drain_qualification::{
        DrainQualificationError as Refusal, TransactionDrainQualification as Qualification,
    };

    let authority = Qualification::from_verified_limits([1; 32], 60, 120).unwrap();
    assert_eq!(
        authority.seconds(Some(0), 86_401),
        Err(Refusal::ObservedLifetime(60))
    );
    assert_eq!(
        authority.seconds(Some(61), 86_401),
        Err(Refusal::ObservedLifetime(60))
    );
    assert_eq!(authority.seconds(None, 86_401), Err(Refusal::MinimumDrain));
    assert_eq!(authority.seconds(Some(60), 0), Ok(120));
    assert_eq!(authority.seconds(Some(60), 240), Ok(240));
    assert_eq!(authority.seconds(None, 86_400), Ok(86_400));
}

#[test]
fn drain_configuration_checks_minimum_before_authority() {
    use super::drain_qualification::{
        admit_configured_drain, DrainQualificationError as Refusal,
        TransactionDrainQualification as Qualification,
    };

    let authority = Qualification::from_verified_limits([1; 32], 60, 120).unwrap();
    assert_eq!(
        admit_configured_drain(None, 86_401),
        Err(Refusal::MinimumDrain)
    );
    assert_eq!(admit_configured_drain(None, 86_400), Err(Refusal::Required));
    assert_eq!(
        admit_configured_drain(Some(authority), 86_401),
        Err(Refusal::MinimumDrain)
    );
    assert_eq!(
        admit_configured_drain(Some(authority), 86_400),
        Ok(authority)
    );
}

#[test]
fn drain_live_lifetime_accepts_the_inclusive_limit() {
    use super::drain_qualification::live_lifetime_admitted;

    assert!(!live_lifetime_admitted(0));
    assert!(live_lifetime_admitted(1));
    assert!(live_lifetime_admitted(3600));
    assert!(!live_lifetime_admitted(3601));
}

#[test]
fn drain_lifetime_absence_requires_admin_denial() {
    use super::drain_qualification::allow_unobserved_lifetime;

    assert!(allow_unobserved_lifetime(Some(13)));
    assert!(!allow_unobserved_lifetime(None));
    assert!(!allow_unobserved_lifetime(Some(14)));
}

#[test]
fn qualification_record_binds_every_authority_in_order() {
    use super::drain_qualification::{
        observe_optional_drain_evidence, qualify_drain_record, DrainQualificationError as Refusal,
        DrainRecordEvidence, OptionalDrainEvidence, TransactionDrainQualification as Qualification,
    };

    let evidence = || DrainRecordEvidence {
        deployment: "fixture",
        database: "account_store",
        cohort: "fixture/account_store",
        digest: Some([1; 32]),
        lifetime: 60,
        finality: 120,
        execution: observe_optional_drain_evidence(true, Some([2; 32])),
        sandbox: observe_optional_drain_evidence(true, Some([3; 32])),
    };
    let qualify =
        |row| qualify_drain_record(row, "fixture", "account_store", "fixture/account_store");
    let expected = Qualification::from_verified_limits([1; 32], 60, 120)
        .unwrap()
        .with_execution_erasure([2; 32])
        .unwrap()
        .with_sandbox_claims([3; 32])
        .unwrap();
    assert_eq!(qualify(evidence()), Ok(expected));
    for wrong in [
        DrainRecordEvidence {
            deployment: "foreign",
            ..evidence()
        },
        DrainRecordEvidence {
            database: "other_store",
            ..evidence()
        },
        DrainRecordEvidence {
            cohort: "foreign/account_store",
            ..evidence()
        },
    ] {
        assert_eq!(qualify(wrong), Err(Refusal::Required));
    }
    let malformed = observe_optional_drain_evidence(true, None);
    assert!(matches!(malformed, OptionalDrainEvidence::Malformed));
    assert!(matches!(
        observe_optional_drain_evidence(false, None),
        OptionalDrainEvidence::Absent
    ));
    assert_eq!(
        qualify(DrainRecordEvidence {
            execution: malformed,
            sandbox: malformed,
            ..evidence()
        }),
        Err(Refusal::ExecutionEvidenceRequired),
    );
    assert_eq!(
        qualify(DrainRecordEvidence {
            sandbox: OptionalDrainEvidence::Decoded([0; 32]),
            ..evidence()
        }),
        Err(Refusal::SandboxEvidenceRequired),
    );
    assert_eq!(
        qualify(DrainRecordEvidence {
            lifetime: -1,
            execution: malformed,
            ..evidence()
        }),
        Err(Refusal::Required),
    );
}

#[test]
fn drain_refusal_preserves_legacy_parameter_and_cap() {
    use super::drain_qualification::{DrainQualificationError as Error, DrainRefusal};

    for (error, parameter, maximum_seconds) in [
        (
            Error::QualifiedLifetime,
            "qualified transaction lifetime",
            3600,
        ),
        (
            Error::QualifiedFinality,
            "qualified transaction finality",
            86_400,
        ),
        (
            Error::ObservedLifetime(60),
            "transactionLifetimeLimitSeconds",
            60,
        ),
        (
            Error::MinimumDrain,
            "CHRONO_ACCOUNT_ERASURE_TRANSACTION_DRAIN_SECONDS",
            86_400,
        ),
    ] {
        assert_eq!(
            error.refusal(),
            DrainRefusal::Invalid {
                parameter,
                maximum_seconds
            }
        );
    }
    assert_eq!(
        Error::Required.refusal(),
        DrainRefusal::QualificationRequired
    );
    assert_eq!(
        Error::ExecutionEvidenceRequired.refusal(),
        DrainRefusal::ExecutionEvidenceRequired
    );
    assert_eq!(
        Error::SandboxEvidenceRequired.refusal(),
        DrainRefusal::SandboxEvidenceRequired
    );
}
