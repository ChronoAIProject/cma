use cma_core_store::operation_claims::rules::{
    completion_replay, same_bytes, CompletionEvidence, CompletionReplay,
};

#[test]
fn full_outcome_bytes_are_compared() {
    assert!(same_bytes(&[0, 128, 255], &[0, 128, 255]));
    assert!(!same_bytes(&[0, 128, 255], &[0, 128, 254]));
    assert!(!same_bytes(&[0, 128, 255], &[0, 128]));
}

#[test]
fn losing_the_write_acknowledgement_requires_exact_stored_receipt() {
    assert_eq!(
        completion_replay(None, "owner", &[7; 32], &[0, 255]),
        CompletionReplay::Missing,
    );
    for (owner, fingerprint, outcome, expected) in [
        (
            None,
            &[7][..],
            Some(&[0, 255][..]),
            CompletionReplay::Replaced,
        ),
        (Some("previous"), &[7][..], None, CompletionReplay::Replaced),
        (
            Some("owner"),
            &[7][..],
            None,
            CompletionReplay::MalformedFingerprint { width: 1 },
        ),
        (
            Some("owner"),
            &[8; 32][..],
            None,
            CompletionReplay::ChangedFingerprint,
        ),
        (
            Some("owner"),
            &[7; 32][..],
            None,
            CompletionReplay::Unfinished,
        ),
        (
            Some("owner"),
            &[7; 32][..],
            Some(&[0][..]),
            CompletionReplay::DifferentOutcome,
        ),
        (
            Some("owner"),
            &[7; 32][..],
            Some(&[0, 255][..]),
            CompletionReplay::Confirmed,
        ),
    ] {
        assert_eq!(
            completion_replay(
                Some(CompletionEvidence {
                    owner,
                    fingerprint,
                    outcome
                }),
                "owner",
                &[7; 32],
                &[0, 255],
            ),
            expected,
        );
    }
}

#[test]
fn reservation_keeps_submillisecond_time() {
    use cma_core_store::operation_claims::rules::claim_time_elapsed;

    assert!(!claim_time_elapsed(-1, -1_000_001));
    assert!(claim_time_elapsed(-1, -1_000_000));
    assert!(claim_time_elapsed(-1, -999_999));
    assert!(!claim_time_elapsed(1, 999_999));
    assert!(claim_time_elapsed(1, 1_000_000));
    assert!(claim_time_elapsed(i64::MIN, i128::MAX));
    assert!(!claim_time_elapsed(i64::MAX, i128::MIN));
}

#[test]
fn completed_expiry_precedes_fingerprint_validation() {
    use cma_core_store::operation_claims::rules::{
        reservation_decision, ReservationDecision, ReservationEvidence,
    };
    let stored = |fingerprint, outcome, recovery_required| ReservationEvidence {
        fingerprint,
        outcome,
        expires_at_ms: Some(1),
        lease_expires_at_ms: Some(2),
        recovery_required,
    };
    assert_eq!(
        reservation_decision(Some(stored(&[7], Some(3), false)), &[8; 32], 1_000_000),
        ReservationDecision::ExpireCompleted,
    );
    assert_eq!(
        reservation_decision(Some(stored(&[7], Some(3), false)), &[8; 32], 999_999),
        ReservationDecision::MalformedFingerprint { width: 1 },
    );
    assert_eq!(
        reservation_decision(Some(stored(&[8; 32], Some(3), true)), &[8; 32], 999_999),
        ReservationDecision::Complete(3),
    );
    assert_eq!(
        reservation_decision(Some(stored(&[8; 32], None, true)), &[8; 32], 1_999_999),
        ReservationDecision::RecoveryRequired,
    );
    assert_eq!(
        reservation_decision(Some(stored(&[8; 32], None, false)), &[8; 32], 1_999_999),
        ReservationDecision::Pending,
    );
    assert_eq!(
        reservation_decision(Some(stored(&[8; 32], None, false)), &[8; 32], 2_000_000),
        ReservationDecision::FenceForRecovery,
    );
}
