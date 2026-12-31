use cma_core_store::agent_capacity_recovery::{
    receipt_read::{
        recovery_publication_row, recovery_receipt_event, recovery_receipt_request_matches,
        recovery_receipt_step, ReceiptReadFailure, ReceiptRequest,
    },
    result_rules::{RecoveryIdentity, ResultPhase},
};

#[test]
fn admission_uses_original_and_other_revisions_use_exact_step() {
    assert_eq!(recovery_receipt_step(1), None);
    for revision in [0, 2, 40, u64::MAX] {
        assert_eq!(recovery_receipt_step(revision), Some(revision));
    }
}

#[test]
fn completed_work_reads_only_its_retained_sequence() {
    assert_eq!(recovery_receipt_event(ResultPhase::Completed, 40), Some(40));
    for phase in [
        ResultPhase::Admitted,
        ResultPhase::Attaching,
        ResultPhase::Superseded,
    ] {
        assert_eq!(recovery_receipt_event(phase, 40), None);
    }
}

#[test]
fn readback_requires_the_entire_original_request() {
    let request = ReceiptRequest {
        identity: RecoveryIdentity {
            agent: "agent",
            key: "original",
            fingerprint: "fingerprint",
        },
        failure_sequence: 40,
        requested_at: "2026-11-11T00:00:00Z",
    };
    assert!(recovery_receipt_request_matches(request, request));
    for identity in [
        RecoveryIdentity {
            agent: "different",
            ..request.identity
        },
        RecoveryIdentity {
            key: "different",
            ..request.identity
        },
        RecoveryIdentity {
            fingerprint: "different",
            ..request.identity
        },
    ] {
        assert!(!recovery_receipt_request_matches(
            ReceiptRequest {
                identity,
                ..request
            },
            request
        ));
    }
    for changed in [
        ReceiptRequest {
            failure_sequence: 41,
            ..request
        },
        ReceiptRequest {
            requested_at: "2026-11-11T00:00:01Z",
            ..request
        },
    ] {
        assert!(!recovery_receipt_request_matches(changed, request));
    }
}

#[test]
fn publication_absence_remains_unresolved() {
    let row = mongodb::bson::doc! {"_id": "original"};
    assert!(matches!(
        recovery_publication_row::<_, u64>(Ok(Some(row.clone()))),
        Ok(value) if value == row
    ));
    assert!(matches!(
        recovery_publication_row::<mongodb::bson::Document, u64>(Ok(None)),
        Err(ReceiptReadFailure::Unresolved)
    ));
    assert!(matches!(
        recovery_publication_row::<mongodb::bson::Document, u64>(Err(17)),
        Err(ReceiptReadFailure::Driver(17))
    ));
}
