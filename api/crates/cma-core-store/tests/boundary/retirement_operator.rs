use cma_core_store::sandbox_storage::retirement_operator::*;
use cma_sandbox_domain::{
    lease::{LeaseObservation, MajorOpKind},
    status::SandboxStatus,
    OpExecPhase,
};

fn held(id: &str, kind: MajorOpKind, fence: u64) -> LeaseObservation<'_> {
    LeaseObservation {
        id,
        kind,
        fence,
        owner: "holder",
        until_ms: 300,
        deadline_ms: 930,
        phase: OpExecPhase::Executing,
        origin: 17,
    }
}

#[test]
fn operator_recovery_keeps_original_target_and_refusal_order() {
    use MajorOpKind::{PauseSandbox, RetireSandbox};
    use SandboxStatus::{Active, Paused, Retired, Retiring};

    assert!(matches!(
        operator_retirement_read(Err::<Option<u64>, _>("first failure")),
        OperatorRetirementRead::Failed("first failure")
    ));
    assert!(matches!(
        operator_retirement_read(Ok::<_, &str>(Some(71))),
        OperatorRetirementRead::Found(71)
    ));
    assert!(matches!(
        operator_retirement_read(Ok::<Option<u64>, &str>(None)),
        OperatorRetirementRead::Missing
    ));
    assert!(matches!(
        operator_seal_route(
            Some((101, held("retire", RetireSandbox, 31))),
            "retire",
            31,
            false
        ),
        OperatorSealRoute::Recover(101)
    ));
    assert!(matches!(
        operator_seal_route(
            Some((103, held("retire", RetireSandbox, 31))),
            "retire",
            31,
            true
        ),
        OperatorSealRoute::ReadSeal(103)
    ));
    for lease in [
        held("different", RetireSandbox, 31),
        held("retire", PauseSandbox, 31),
        held("retire", RetireSandbox, 17),
    ] {
        assert!(matches!(
            operator_seal_route(Some((43, lease)), "retire", 31, true),
            OperatorSealRoute::Conflict
        ));
    }

    let original = OperatorAdmissionEvidence {
        status: Retiring,
        predecessor_revision: 17,
        current_revision: 18,
        original_operation: "retire",
        admission_operation: "retire",
        lease_operation: "retire",
        admission_fence: 31,
        lease_fence: 31,
        has_expected_debts: false,
        has_no_effect_proofs: false,
    };
    assert!(operator_unsealed_admission(original));
    for wrong in [
        OperatorAdmissionEvidence {
            status: Paused,
            ..original
        },
        OperatorAdmissionEvidence {
            predecessor_revision: 19,
            ..original
        },
        OperatorAdmissionEvidence {
            predecessor_revision: u64::MAX,
            current_revision: 0,
            ..original
        },
        OperatorAdmissionEvidence {
            original_operation: "foreign",
            ..original
        },
        OperatorAdmissionEvidence {
            admission_operation: "foreign",
            ..original
        },
        OperatorAdmissionEvidence {
            lease_operation: "foreign",
            ..original
        },
        OperatorAdmissionEvidence {
            admission_fence: 17,
            ..original
        },
        OperatorAdmissionEvidence {
            lease_fence: 17,
            ..original
        },
        OperatorAdmissionEvidence {
            has_expected_debts: true,
            ..original
        },
        OperatorAdmissionEvidence {
            has_no_effect_proofs: true,
            ..original
        },
    ] {
        assert!(!operator_unsealed_admission(wrong));
    }
    assert_eq!(operator_admitted_at(930, 230), Some(700));
    assert_eq!(operator_admitted_at(10, 17), Some(-7));
    assert_eq!(operator_admitted_at(i64::MIN, 1), None);
    assert_eq!(operator_admitted_at(i64::MAX, -1), None);
    assert!(operator_rebuilt_lease_matches(OperatorRebuiltLease::Seal {
        exact: true
    }));
    for rebuilt in [
        OperatorRebuiltLease::Seal { exact: false },
        OperatorRebuiltLease::Replay,
        OperatorRebuiltLease::Refused,
    ] {
        assert!(!operator_rebuilt_lease_matches(rebuilt));
    }
    let change = Some((Paused, Retiring));
    assert!(operator_admission_event_matches(
        "sandbox", "sandbox", change, Paused
    ));
    assert!(!operator_admission_event_matches(
        "foreign", "sandbox", change, Paused
    ));
    assert!(!operator_admission_event_matches(
        "sandbox", "sandbox", change, Active
    ));
    assert!(!operator_admission_event_matches(
        "sandbox",
        "sandbox",
        Some((Paused, Retired)),
        Paused
    ));
    assert!(!operator_admission_event_matches(
        "sandbox", "sandbox", None, Paused
    ));
}
