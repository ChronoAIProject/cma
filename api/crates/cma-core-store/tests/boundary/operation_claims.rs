use cma_core_store::operation_claims::rules::{
    completion_replay, reservation_attempts, reservation_reply, same_bytes, CompletionEvidence,
    CompletionReplay,
};
use cma_core_store::CoreStore;
use layer2_core::{OperationReservation, OperationStore, StoreError};

#[test]
fn claim_reservation_uses_three_attempts() {
    assert_eq!(reservation_attempts().collect::<Vec<_>>(), [0, 1, 2]);
}

#[test]
fn simple_reservation_keeps_the_original_reply() {
    for replaced_expired in [false, true] {
        let reservation = OperationReservation::Complete(vec![0, 7, 255]);
        assert_eq!(
            reservation_reply(Ok((reservation.clone(), replaced_expired))),
            Ok(reservation),
        );
    }
    let error = StoreError::RevisionConflict {
        expected: 7,
        actual: 9,
    };
    assert_eq!(reservation_reply(Err(error.clone())), Err(error));
}

#[tokio::test]
async fn core_store_reports_its_folded_claim_capability() {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:27017")
        .await
        .unwrap();
    let store = CoreStore::new(client.database("operation_claim_capability"));
    assert!(store.supports_folded_command_claim());
}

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

#[test]
fn only_current_schema_and_single_write_duplicates_are_accepted() {
    use cma_core_store::operation_claims::rules::{
        operation_schema_matches, single_write_duplicate_key,
    };

    assert!(!operation_schema_matches(0));
    assert!(operation_schema_matches(1));
    assert!(!operation_schema_matches(2));
    assert!(single_write_duplicate_key(Some(11000)));
    assert!(!single_write_duplicate_key(Some(11001)));
    assert!(!single_write_duplicate_key(None));
}

#[test]
fn completion_preserves_the_original_claim_and_deadline() {
    use cma_core_store::operation_claims::rules::{completion_write, ClaimScope};

    let scope = ClaimScope {
        subject: "owner-a",
        operation: "operation-a",
        key: "key-a",
    };
    let fingerprint = [7; 32];
    assert!(completion_write(scope, "claim-a", &fingerprint, [1, 255], None::<i64>).is_none());
    let write = completion_write(scope, "claim-a", &fingerprint, [1, 255], Some(700)).unwrap();
    assert_eq!(
        (write.scope_path, write.schema_path, write.schema),
        ("_id", "document_schema_version", 1)
    );
    assert_eq!(
        (write.scope.subject, write.scope.operation, write.scope.key),
        ("owner-a", "operation-a", "key-a")
    );
    assert_eq!((write.owner_path, write.claim_id), ("claim_id", "claim-a"));
    assert_eq!(
        (write.fingerprint_path, write.fingerprint),
        ("fingerprint", &[7; 32])
    );
    assert_eq!((write.outcome_path, write.outcome), ("outcome", [1, 255]));
    assert_eq!(
        (write.recovery_path, write.recovery_required),
        ("recovery_required", false)
    );
    assert_eq!((write.expiry_path, write.expires_at), ("expires_at", 700));
}

#[test]
fn ledger_selectors_keep_distinct_expiry_and_recovery_authority() {
    use cma_core_store::operation_claims::rules::{
        claim_selector, ClaimScope, ClaimSelection, ClaimSelectorRequest,
    };

    let scope = ClaimScope {
        subject: "owner-a",
        operation: "operation-a",
        key: "key-a",
    };
    let held = claim_selector::<i64>(scope, ClaimSelectorRequest::Held);
    assert_eq!(
        (held.scope_path, held.schema_path, held.schema),
        ("_id", "document_schema_version", 1)
    );
    assert!(matches!(held.predicate, ClaimSelection::Held));
    let expired = claim_selector(scope, ClaimSelectorRequest::Expire { now: 70 });
    assert!(matches!(
        expired.predicate,
        ClaimSelection::Expire {
            outcome_path: "outcome",
            outcome_type: "binData",
            expiry_path: "expires_at",
            before_or_at: "$lte",
            now: 70,
        }
    ));
    let fingerprint = [7; 32];
    let recovery = claim_selector(
        scope,
        ClaimSelectorRequest::Recover {
            fingerprint: &fingerprint,
            now: 75,
        },
    );
    assert!(matches!(recovery.predicate, ClaimSelection::Recover {
        fingerprint_path: "fingerprint", fingerprint: original, outcome_path: "outcome",
        recovery_path: "recovery_required", lease_path: "lease_expires_at", before_or_at: "$lte", now: 75,
    } if original == &[7; 32]));
}
