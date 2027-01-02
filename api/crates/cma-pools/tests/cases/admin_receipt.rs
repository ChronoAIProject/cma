use cma_pools::{
    encode_accepted_pool_admin_receipt, encode_settled_pool_admin_receipt,
    pool_admin_receipt_expires_at, pool_admin_receipt_selection,
    warm_pool::{WarmPoolLane, WarmPoolStatus},
    AdminPoolWriteKind, AdminSettledOutcome, PoolAdminReceiptInput, PoolAdminSelectedReceipt,
};
use mongodb::bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime};

#[test]
fn pool_operator_receipts_expire_one_day_after_settlement() {
    assert_eq!(pool_admin_receipt_expires_at(10), 86_400_010);
    assert_eq!(
        pool_admin_receipt_expires_at(i64::MIN),
        i64::MIN + 86_400_000
    );
    assert_eq!(pool_admin_receipt_expires_at(i64::MAX - 1), i64::MAX);
}

#[test]
fn pool_operator_receipts_keep_only_the_actual_selection() {
    let create = AdminPoolWriteKind::Create {
        image: "example.invalid/runtime:v1".into(),
        lane: WarmPoolLane::Agent,
        target_replicas: 4,
        isolation_profile_sha256: "fixture".into(),
    };
    for kind in [
        AdminPoolWriteKind::Resize { target_replicas: 4 },
        AdminPoolWriteKind::Reconcile,
    ] {
        assert_eq!(pool_admin_receipt_selection(&kind, 7, Some(4)), None);
    }
    assert_eq!(
        pool_admin_receipt_selection(&create, 7, Some(4)),
        Some((7, Some(4)))
    );
    assert_eq!(
        pool_admin_receipt_selection::<u64, u64>(&create, 7, None),
        Some((7, None))
    );
}

#[test]
fn accepted_pool_receipt_preserves_the_selection_and_predecessor() {
    let id = doc! {"subject": "subject", "operation": "route", "key": "scoped-key"};
    let fingerprint = [7_u8; 32];
    let stored = encode_accepted_pool_admin_receipt(
        PoolAdminReceiptInput {
            id: &id,
            schema_version: 1,
            op_id: "op",
            fingerprint: &fingerprint,
            payload_digest: "digest",
            pool_id: "pool-1",
            now_ms: 1,
        },
        Some(PoolAdminSelectedReceipt {
            target: doc! {"_id": "pool-1"},
            disabled: Some(doc! {"pool_id": "old-pool"}),
        }),
    );
    let expected = doc! {
        "_id": id,
        "document_schema_version": 1_i64,
        "claim_id": "op",
        "fingerprint": Binary { subtype: BinarySubtype::Generic, bytes: vec![7; 32] },
        "payload_digest": "digest",
        "outcome": Bson::Null,
        "recovery_required": false,
        "expires_at": Bson::Null,
        "pool_id": "pool-1",
        "admin_state": "accepted",
        "created_at_ms": 1_i64,
        "selected_target": {"_id": "pool-1"},
        "disabled_pool": {"pool_id": "old-pool"},
    };
    assert_eq!(stored.to_vec().unwrap(), expected.to_vec().unwrap());
}

#[test]
fn settled_pool_receipt_preserves_the_exact_response_and_expiry() {
    let stored = encode_settled_pool_admin_receipt(
        &AdminSettledOutcome {
            pool_id: "pool-1".into(),
            status_code: 202,
            status: WarmPoolStatus::Active,
            target_replicas: 3,
            settled_at_ms: 10,
        },
        10,
        Some("next-op"),
    )
    .unwrap();
    let expected = doc! {
        "outcome": Binary {
            subtype: BinarySubtype::Generic,
            bytes: br#"{"pool_id":"pool-1","status_code":202,"status":"active","target_replicas":3,"settled_at_ms":10}"#.to_vec(),
        },
        "admin_state": "settled",
        "expires_at": DateTime::from_millis(86_400_010),
        "superseded_by": "next-op",
    };
    assert_eq!(stored.to_vec().unwrap(), expected.to_vec().unwrap());
    for (status, literal) in [
        (WarmPoolStatus::Preparing, "preparing"),
        (WarmPoolStatus::Active, "active"),
        (WarmPoolStatus::Draining, "draining"),
        (WarmPoolStatus::Removing, "removing"),
        (WarmPoolStatus::Retired, "retired"),
    ] {
        let outcome = AdminSettledOutcome {
            pool_id: "pool-1".into(),
            status_code: 202,
            status,
            target_replicas: 3,
            settled_at_ms: 10,
        };
        let wire = encode_settled_pool_admin_receipt(&outcome, 10, None).unwrap();
        let Some(Bson::Binary(receipt)) = wire.get("outcome") else {
            panic!("expected a binary JSON receipt");
        };
        assert_eq!(receipt.bytes, serde_json::to_vec(&outcome).unwrap());
        assert_eq!(
            serde_json::from_slice::<AdminSettledOutcome>(&receipt.bytes).unwrap(),
            outcome
        );
        let fields: serde_json::Value = serde_json::from_slice(&receipt.bytes).unwrap();
        assert_eq!(fields["status"], literal);
    }
}
