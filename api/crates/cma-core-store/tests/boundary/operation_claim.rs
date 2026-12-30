use cma_core_store::sandbox_storage::operation_claim::{
    operation_claim_admission, operation_claim_read, operation_claim_successor, ClaimAdmission,
    ClaimEpoch, ClaimLeaseRead, ClaimPolicy,
};
use cma_sandbox_domain::OpExecPhase;

#[test]
fn claim_admission_refusal_precedes_epoch_validation() {
    use ClaimAdmission::{InvalidCustody, Proceed, Superseded};
    use ClaimPolicy::{Expired, TerminatedOwner, Unclaimed};

    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "a", 4),
        Proceed
    ));
    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "a", 5),
        InvalidCustody
    ));
    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "b", 4),
        InvalidCustody
    ));
    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "b", 5),
        Proceed
    ));
    assert!(matches!(
        operation_claim_admission(Expired, "a", 4, "", 5),
        InvalidCustody
    ));
    assert!(matches!(
        operation_claim_admission(TerminatedOwner, "a", 4, "a", 5),
        Superseded
    ));
    assert!(matches!(
        operation_claim_admission(TerminatedOwner, "a", 4, "b", 5),
        Proceed
    ));
    assert!(matches!(
        operation_claim_admission(Unclaimed, "a", 4, "b", 3),
        Superseded
    ));
    assert!(matches!(
        operation_claim_admission(Unclaimed, "unclaimed", 4, "b", 5),
        Proceed
    ));
    assert!(matches!(
        operation_claim_admission(Unclaimed, "unclaimed", 4, "unclaimed", 4),
        Superseded
    ));
}

#[test]
fn claim_reads_exact_expiry_and_checks_only_terminated_member() {
    let expired = operation_claim_read(ClaimPolicy::Expired, "a", OpExecPhase::Executing, 40, 80);
    assert_eq!(expired.terminated_member, None);
    assert_eq!(expired.phase, OpExecPhase::Executing);
    assert!(!expired.require_live_lease);
    assert_eq!(expired.retry_due_at, 80);
    assert!(matches!(
        expired.lease,
        ClaimLeaseRead::Expired {
            observed: 40,
            at_most: 80
        }
    ));

    let terminated = operation_claim_read(
        ClaimPolicy::TerminatedOwner,
        "a",
        OpExecPhase::FencingRollback,
        40,
        80,
    );
    assert_eq!(terminated.terminated_member, Some("a"));
    assert_eq!(terminated.phase, OpExecPhase::FencingRollback);
    assert!(!terminated.require_live_lease);
    assert_eq!(terminated.retry_due_at, 80);
    assert!(matches!(terminated.lease, ClaimLeaseRead::Exact(40)));

    let unclaimed = operation_claim_read(
        ClaimPolicy::Unclaimed,
        "unclaimed",
        OpExecPhase::Executing,
        90,
        80,
    );
    assert_eq!(unclaimed.terminated_member, None);
    assert!(matches!(unclaimed.lease, ClaimLeaseRead::Exact(90)));
}

#[test]
fn claim_successor_keeps_missing_epoch_and_floors_only_replacement() {
    let missing = operation_claim_successor("a", 0, "b", 1);
    assert_eq!(missing.replacement, Some("b"));
    assert!(matches!(missing.epoch, ClaimEpoch::Exact(0)));

    let incumbent = operation_claim_successor("a", 4, "a", 4);
    assert_eq!(incumbent.replacement, None);
    assert!(matches!(incumbent.epoch, ClaimEpoch::Exact(4)));

    let replacement = operation_claim_successor("a", 4, "b", 5);
    assert_eq!(replacement.replacement, Some("b"));
    assert!(matches!(
        replacement.epoch,
        ClaimEpoch::AfterReservations(5)
    ));
}
