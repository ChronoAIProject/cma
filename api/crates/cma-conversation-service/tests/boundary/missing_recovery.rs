use cma_conversation_service::missing_recovery::{
    reconciliation_pending, recovery_after_capacity, recovery_after_inspection, recovery_agent,
    CapacityObservation, MissingRecovery,
};

#[test]
fn store_read_keeps_the_exact_agent_or_refusal() {
    assert_eq!(
        recovery_agent::<_, ()>(Ok(Some("original"))),
        Ok("original")
    );
    assert_eq!(
        recovery_agent::<u64, ()>(Ok(None)),
        Err(MissingRecovery::Superseded)
    );
    assert_eq!(
        recovery_agent::<u64, _>(Err("dropped connection")),
        Err(MissingRecovery::StoreUnavailable)
    );
}

#[test]
fn inspection_failure_and_park_precede_recovery_eligibility() {
    for eligible in [false, true] {
        assert_eq!(
            recovery_after_inspection(Err("dropped connection"), eligible),
            Err(MissingRecovery::StoreUnavailable)
        );
        assert_eq!(
            recovery_after_inspection::<()>(Ok(true), eligible),
            Err(MissingRecovery::InspectionParked)
        );
    }
    assert_eq!(
        recovery_after_inspection::<()>(Ok(false), false),
        Err(MissingRecovery::NotEligible)
    );
    assert_eq!(recovery_after_inspection::<()>(Ok(false), true), Ok(()));
}

#[test]
fn capacity_keeps_exact_ordinary_revision_and_distinct_outcomes() {
    use CapacityObservation::*;

    assert_eq!(recovery_after_capacity(17, None), Ok(()));
    assert_eq!(
        recovery_after_capacity(
            17,
            Some(Ordinary {
                expected_revision: 17
            })
        ),
        Ok(())
    );
    for changed in [16, 18] {
        assert_eq!(
            recovery_after_capacity(
                17,
                Some(Ordinary {
                    expected_revision: changed
                })
            ),
            Err(MissingRecovery::Superseded)
        );
    }
    for (observed, refusal) in [
        (Recovered, MissingRecovery::AlreadyScheduled),
        (Deferred, MissingRecovery::CapacityDeferred),
        (InvalidEvidence, MissingRecovery::CapacityInvalidEvidence),
        (Unavailable, MissingRecovery::CapacityUnavailable),
    ] {
        assert_eq!(recovery_after_capacity(17, Some(observed)), Err(refusal));
    }
}

#[test]
fn only_pending_reconciliation_requests_attachment() {
    use MissingRecovery::*;
    assert!(reconciliation_pending(ReconciliationPending));
    for outcome in [
        Attached,
        AlreadyScheduled,
        Superseded,
        NotEligible,
        InspectionParked,
        CapacityDeferred,
        CapacityInvalidEvidence,
        CapacityUnavailable,
        StoreUnavailable,
    ] {
        assert!(!reconciliation_pending(outcome), "{outcome:?}");
    }
}
