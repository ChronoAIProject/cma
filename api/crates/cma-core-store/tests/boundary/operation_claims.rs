use cma_core_store::operation_claims::rules::{
    completion_replay, reservation_attempts, reservation_reply, same_bytes, CompletionEvidence,
    CompletionReplay,
};
use cma_core_store::operation_claims::{
    folded_retirement::{
        claim_id_bson, committed_claim_filter, completed_claim_document, evaluate_prefetched_claim,
        operation_claim_collision, FoldedClaimDecision, OperationClaimCollision,
    },
    rules::claim_insert_collision,
};
use cma_core_store::{sandbox_transactions::ApplyError, CoreStore};
use layer2_core::{
    sandbox::store::SandboxStoreError, OperationClaim, OperationReservation, OperationStore,
    StoreError, SubjectId,
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime, Document};
use std::time::{Duration, SystemTime};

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

fn folded_claim(retention: Duration) -> OperationClaim {
    OperationClaim::new(
        SubjectId("owner".into()),
        "retire_sandbox",
        "request",
        [7; 32],
        SystemTime::UNIX_EPOCH + Duration::from_millis(1_234),
        retention,
    )
}

fn bytes(subtype: BinarySubtype, bytes: &[u8]) -> Bson {
    Bson::Binary(Binary {
        subtype,
        bytes: bytes.to_vec(),
    })
}

#[test]
fn folded_claim_replays_only_an_identical_retained_row() {
    let claim = folded_claim(Duration::from_secs(60));
    let generic = |value: &[u8]| bytes(BinarySubtype::Generic, value);
    let row = doc! {
        "document_schema_version": 1_i64,
        "fingerprint": generic(&[7; 32]),
        "outcome": generic(&[0, 255]),
        "expires_at": DateTime::MAX,
    };
    let with = |field: &str, value: Bson| -> Document {
        let mut changed = row.clone();
        changed.insert(field, value);
        changed
    };
    let without = |field: &str| -> Document {
        let mut changed = row.clone();
        changed.remove(field);
        changed
    };
    let replay = || FoldedClaimDecision::Replay(vec![0, 255]);
    for (row, expected) in [
        (row.clone(), replay()),
        (with("document_schema_version", Bson::Int32(1)), replay()),
        (without("expires_at"), replay()),
        (with("expires_at", Bson::Null), replay()),
        (
            with("outcome", generic(&[])),
            FoldedClaimDecision::Replay(vec![]),
        ),
        (
            without("document_schema_version"),
            FoldedClaimDecision::Fallback,
        ),
        (
            with("document_schema_version", Bson::Int64(2)),
            FoldedClaimDecision::Fallback,
        ),
        (
            with("document_schema_version", Bson::Double(1.0)),
            FoldedClaimDecision::Fallback,
        ),
        (without("outcome"), FoldedClaimDecision::Fallback),
        (with("outcome", Bson::Null), FoldedClaimDecision::Fallback),
        (
            with("outcome", bytes(BinarySubtype::Uuid, &[0, 255])),
            FoldedClaimDecision::Fallback,
        ),
        (
            with("outcome", Bson::String("sealed".into())),
            FoldedClaimDecision::Fallback,
        ),
        (
            with("expires_at", DateTime::from_millis(0).into()),
            FoldedClaimDecision::Fallback,
        ),
        (without("fingerprint"), FoldedClaimDecision::Fallback),
        (
            with("fingerprint", generic(&[7; 31])),
            FoldedClaimDecision::Fallback,
        ),
        (
            with("fingerprint", bytes(BinarySubtype::Uuid, &[7; 32])),
            FoldedClaimDecision::Fallback,
        ),
        (
            with("fingerprint", generic(&[8; 32])),
            FoldedClaimDecision::FingerprintMismatch,
        ),
    ] {
        assert_eq!(evaluate_prefetched_claim(&claim, &row), expected, "{row}");
    }

    let mut unfinished = with("fingerprint", generic(&[8; 32]));
    unfinished.remove("outcome");
    unfinished.insert("expires_at", DateTime::from_millis(0));
    assert_eq!(
        evaluate_prefetched_claim(&claim, &unfinished),
        FoldedClaimDecision::FingerprintMismatch
    );
}

#[test]
fn folded_claim_reads_and_writes_keep_the_ledger_format() {
    let claim = folded_claim(Duration::from_secs(60));
    let id = doc! {"subject": "owner", "operation": "retire_sandbox", "key": "request"};
    assert_eq!(claim_id_bson(&claim), Bson::Document(id.clone()));
    assert_eq!(
        committed_claim_filter(&claim),
        doc! {
            "_id": id.clone(),
            "document_schema_version": 1_i64,
            "claim_id": claim.claim_id(),
            "outcome": {"$type": "binData"},
        }
    );

    let before = SystemTime::now();
    let row = completed_claim_document(&claim, vec![0, 255]).expect("encode a completed claim");
    let expiry = row
        .get_datetime("expires_at")
        .expect("an expiry")
        .to_system_time();
    assert!(expiry + Duration::from_millis(1) > before + Duration::from_secs(60));
    assert!(expiry <= SystemTime::now() + Duration::from_secs(60));
    assert_eq!(
        row,
        doc! {
            "_id": id,
            "document_schema_version": 1_i64,
            "claim_id": claim.claim_id(),
            "fingerprint": bytes(BinarySubtype::Generic, &[7; 32]),
            "outcome": bytes(BinarySubtype::Generic, &[0, 255]),
            "lease_expires_at": DateTime::from_millis(1_234),
            "recovery_required": false,
            "expires_at": *row.get_datetime("expires_at").expect("an expiry"),
        }
    );
    assert_eq!(
        evaluate_prefetched_claim(&claim, &row),
        FoldedClaimDecision::Replay(vec![0, 255])
    );
    assert!(matches!(
        completed_claim_document(&folded_claim(Duration::MAX), vec![]),
        Err(ApplyError::Domain(SandboxStoreError::Corrupt(message)))
            if message == "operation outcome retention overflowed"
    ));
}

#[test]
fn folded_claim_insert_reports_only_a_known_duplicate() {
    assert!(claim_insert_collision(false, true));
    assert!(!claim_insert_collision(true, true));
    assert!(!claim_insert_collision(false, false));
    assert!(!claim_insert_collision(true, false));
    let original = mongodb::error::Error::custom("duplicate");
    let ApplyError::Driver(error) = operation_claim_collision(original) else {
        panic!("a collision stays a driver error");
    };
    let collision = error
        .get_custom::<OperationClaimCollision>()
        .expect("the collision marker");
    assert_eq!(collision.0.get_custom::<&str>(), Some(&"duplicate"));
}

#[test]
fn clock_offset_and_outcome_expiry_keep_their_direction_and_rows() {
    use cma_core_store::operation_claims::rules::{epoch_offset_nanos, outcome_expiry};
    assert_eq!(epoch_offset_nanos(Ok((2, 7))), 2_000_000_007);
    assert_eq!(epoch_offset_nanos(Err((2, 7))), -2_000_000_007);
    assert_eq!(
        epoch_offset_nanos(Err((u64::MAX, 999_999_999))),
        -(u64::MAX as i128 * 1_000_000_000 + 999_999_999)
    );
    let expiry = outcome_expiry();
    assert_eq!(expiry.key, ("expires_at", 1));
    assert_eq!(expiry.outcome, ("outcome", "$type", "binData"));
    assert_eq!(expiry.delay_seconds, 0);
}

#[tokio::test]
async fn the_store_port_forwards_one_reservation_and_its_completion() {
    use super::scripted_peer::{batch, Peer};

    let claim = OperationClaim::new(
        SubjectId("owner".into()),
        "fixture.operation",
        "key-a",
        [7; 32],
        SystemTime::now() + Duration::from_secs(60),
        Duration::from_secs(600),
    );
    let peer = Peer::start([doc! {"ok": 1, "n": 1}, doc! {"ok": 1, "n": 1}]).await;
    let store = CoreStore::new(peer.client.database("peer"));
    let port: &dyn OperationStore = &store;
    assert_eq!(
        port.reserve(&claim).await,
        Ok(OperationReservation::Acquired)
    );
    assert_eq!(
        port.reserve_detailed(&claim).await,
        Ok((OperationReservation::Acquired, false))
    );
    let inserted = peer.commands();
    assert_eq!(inserted.len(), 2);
    for command in &inserted {
        assert_eq!(command.get_str("insert").unwrap(), "operation_claims");
        let row = command.get_array("documents").unwrap()[0]
            .as_document()
            .unwrap();
        assert_eq!(row.get_str("claim_id").unwrap(), claim.claim_id());
        assert_eq!(row.get_binary_generic("fingerprint").unwrap(), &vec![7; 32]);
    }

    // One matched row confirms the outcome. Otherwise the stored row decides.
    peer.plan([doc! {"ok": 1, "n": 1, "nModified": 1}]);
    assert_eq!(port.complete(&claim, vec![0, 255]).await, Ok(()));
    let commands = peer.commands();
    assert_eq!(commands.len(), 1);
    let update = commands[0].get_array("updates").unwrap()[0]
        .as_document()
        .unwrap();
    let set = update
        .get_document("u")
        .unwrap()
        .get_document("$set")
        .unwrap();
    assert_eq!(set.get_binary_generic("outcome").unwrap(), &vec![0, 255]);

    peer.plan([
        doc! {"ok": 1, "n": 0, "nModified": 0},
        batch("operation_claims", []),
    ]);
    assert_eq!(
        port.complete(&claim, vec![0, 255]).await,
        Err(StoreError::Malformed(
            "operation claim disappeared before completion".into()
        ))
    );
    assert_eq!(peer.commands().len(), 2);
}
