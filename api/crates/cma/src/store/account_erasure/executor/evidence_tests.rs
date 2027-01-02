use super::*;
use crate::store::account_deletions::MongoAccountDeletionStore;
use crate::store::account_erasure::executor::tests::{completed_receipt, Lines};
use crate::store::account_erasure::tests::database;
use crate::store::schema::DOCUMENT_SCHEMA_VERSION;
use futures_util::stream;
use tracing_subscriber::prelude::*;

pub(in crate::store::account_erasure::executor) fn receipt_fixture(id: &str, at: &str) -> Document {
    use layer2_core::account_deletion::ErasureStep;
    let mut receipt = AccountDeletion::request(
        AccountDeletionId(id.into()),
        SubjectId::new("fixture-owner"),
        at,
    )
    .unwrap();
    receipt.subject = None;
    receipt.active_subject_hash = None;
    receipt.status = AccountDeletionStatus::Completed;
    receipt.step = ErasureStep::VerifyNoResidue;
    receipt.completed_at = Some(at.to_owned());
    let mut row = mongodb::bson::serialize_to_document(&receipt).unwrap();
    row.remove("id");
    row.insert("_id", id);
    row.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
    row
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn cursor_failure_preserves_partial_publication_and_retries_remaining_evidence() {
    let lines = Lines::default();
    let _subscriber =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let db = database().await;
    let rows = db.collection::<Document>(DRAIN_EVIDENCE);
    let good_row = |id: &str| {
        let evidence = Evidence {
            receipt_id: id.to_owned(),
            sandbox_ids_sha256: "a".repeat(64),
            started_at_ms: 1_000,
            deadline_at_ms: 121_000,
            deadline_reached_at_ms: 121_500,
            qualified_minimum_ms: 120_000,
            fence_recheck_new_rows: 0,
        };
        doc! {
            "_id": id, "evidence": serde_json::to_string(&evidence).unwrap(),
            "committed_at": "2026-12-04T00:02:03Z", "published": false,
        }
    };
    rows.insert_many([
        good_row("acd_11111111111111111111111111111111"),
        good_row("acd_22222222222222222222222222222222"),
        doc! {"_id": 7_i64, "published": false},
    ])
    .await
    .unwrap();

    db.collection::<Document>(RECORDS)
        .insert_many([
            receipt_fixture(
                "acd_11111111111111111111111111111111",
                "2026-12-04T00:02:03Z",
            ),
            receipt_fixture(
                "acd_22222222222222222222222222222222",
                "2026-12-04T00:02:03Z",
            ),
        ])
        .await
        .unwrap();

    let first_batch = stream::iter([
        Ok(doc! {"_id": "acd_11111111111111111111111111111111"}),
        Err(mongodb::error::Error::custom("fixture getMore failed")),
    ]);
    assert!(publish_rows(&db, first_batch).await.is_err());
    let first = lines.drain_lines();
    assert_eq!(first.len(), 1);
    assert!(first[0]
        .2
        .contains("receipt_id=acd_11111111111111111111111111111111 "));
    assert_eq!(
        rows.count_documents(doc! {"published": false})
            .await
            .unwrap(),
        2
    );

    publish_unpublished(&db).await;
    let recovered = lines.drain_lines();
    assert_eq!(recovered.len(), 2);
    assert_eq!(recovered[0], first[0]);
    assert_eq!(
        recovered[1].2,
        "account_erasure_transaction_drain_committed receipt_id=acd_22222222222222222222222222222222 sandbox_ids_sha256=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa started_at_ms=1000 deadline_at_ms=121000 deadline_reached_at_ms=121500 qualified_minimum_ms=120000 fence_recheck_new_rows=0 committed_at=2026-12-04T00:02:03Z"
    );
    assert_eq!(
        rows.count_documents(doc! {"published": false, "_id": 7_i64})
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        rows.count_documents(doc! {"published": true})
            .await
            .unwrap(),
        2
    );
    publish_unpublished(&db).await;
    assert_eq!(lines.drain_lines(), recovered);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn malformed_drain_evidence_stays_pending_until_corrected() {
    let lines = Lines::default();
    let _subscriber =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let db = database().await;
    let rows = db.collection::<Document>(DRAIN_EVIDENCE);
    let id = "acd_33333333333333333333333333333333";
    let evidence = Evidence {
        receipt_id: id.into(),
        sandbox_ids_sha256: "a".repeat(64),
        started_at_ms: 1_000,
        deadline_at_ms: 121_000,
        deadline_reached_at_ms: 121_500,
        qualified_minimum_ms: 120_000,
        fence_recheck_new_rows: 0,
    };
    rows.insert_one(doc! {
        "_id": id,
        "evidence": serde_json::to_string(&evidence).unwrap(),
        "committed_at": "2026-12-04T00:02:03Z", "published": false,
    })
    .await
    .unwrap();

    let stale = mongodb::bson::DateTime::from_millis(
        mongodb::bson::DateTime::now().timestamp_millis() - CLAIM_TIMEOUT_MS - 1,
    );
    publish_unpublished(&db).await;
    assert!(
        lines.drain_lines().is_empty(),
        "missing receipt evidence keeps the row pending"
    );
    assert_eq!(
        rows.count_documents(doc! {"_id": id, "published": false})
            .await
            .unwrap(),
        1
    );
    db.collection::<Document>(RECORDS)
        .insert_one(receipt_fixture(id, "2026-12-04T00:02:03Z"))
        .await
        .unwrap();
    let valid_body = serde_json::to_value(&evidence).unwrap();
    for (field, invalid, committed_at) in [
        (
            "receipt_id",
            serde_json::json!("acd_44444444444444444444444444444444"),
            "2026-12-04T00:02:03Z",
        ),
        (
            "sandbox_ids_sha256",
            serde_json::json!("bad"),
            "2026-12-04T00:02:03Z",
        ),
        ("receipt_id", serde_json::json!(id), "2026-12-32T00:02:03Z"),
        ("receipt_id", serde_json::json!(id), "1970-01-01T00:02:00Z"),
        ("receipt_id", serde_json::json!(id), "2026-12-04T00:02:04Z"),
        (
            "qualified_minimum_ms",
            serde_json::json!(119_999),
            "2026-12-04T00:02:03Z",
        ),
        (
            "deadline_at_ms",
            serde_json::json!(121_001),
            "2026-12-04T00:02:03Z",
        ),
        (
            "deadline_reached_at_ms",
            serde_json::json!(120_999),
            "2026-12-04T00:02:03Z",
        ),
        (
            "fence_recheck_new_rows",
            serde_json::json!(1),
            "2026-12-04T00:02:03Z",
        ),
    ] {
        let mut malformed = valid_body.clone();
        malformed[field] = invalid;
        let changed = rows.update_one(
            doc! {"_id": id, "published": false},
            doc! {"$set": {
                "evidence": malformed.to_string(), "committed_at": committed_at, "claim.at": stale,
            }},
        )
        .await
        .unwrap();
        assert_eq!(changed.matched_count, 1);
        publish_unpublished(&db).await;
        assert!(lines.drain_lines().is_empty(), "{field}: {committed_at}");
        assert_eq!(
            rows.count_documents(doc! {"_id": id, "published": false})
                .await
                .unwrap(),
            1
        );
    }
    let mut empty_receipt = valid_body.clone();
    empty_receipt["receipt_id"] = serde_json::json!("");
    rows.insert_one(doc! {
        "_id": "", "evidence": empty_receipt.to_string(),
        "committed_at": "2026-12-04T00:02:03Z", "published": false,
    })
    .await
    .unwrap();
    let corrected = rows
        .update_one(
            doc! {"_id": id, "published": false},
            doc! {"$set": {
                "evidence": serde_json::to_string(&evidence).unwrap(),
                "committed_at": "2026-12-04T00:02:03Z", "claim.at": stale,
            }},
        )
        .await
        .unwrap();
    assert_eq!(corrected.modified_count, 1);
    publish_unpublished(&db).await;
    publish_unpublished(&db).await;
    let published = lines.drain_lines();
    assert_eq!(published.len(), 1);
    assert_eq!(
        rows.count_documents(doc! {"_id": "", "published": false})
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        published[0].2,
        format!(
            "account_erasure_transaction_drain_committed receipt_id={id} sandbox_ids_sha256={} started_at_ms=1000 deadline_at_ms=121000 deadline_reached_at_ms=121500 qualified_minimum_ms=120000 fence_recheck_new_rows=0 committed_at=2026-12-04T00:02:03Z",
            evidence.sandbox_ids_sha256,
        )
    );
    assert_eq!(
        rows.count_documents(doc! {"_id": id, "published": true})
            .await
            .unwrap(),
        1
    );
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn committed_drain_proof_survives_receipt_expiry_and_rejects_invalid_receipts() {
    let lines = Lines::default();
    let _subscriber =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let db = database().await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let (id, completed_at) = completed_receipt(&db, &store).await;
    let id = id.as_str();
    let filter = doc! {"_id": id};
    let receipts = db.collection::<Document>(RECORDS);
    let rows = db.collection::<Document>(DRAIN_EVIDENCE);
    let original = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let proof = original.get_str(COMPLETION_SHA256).unwrap();
    assert_eq!(original.get_str("committed_at").unwrap(), completed_at);
    assert_eq!(
        proof,
        completion_sha256(id, &completed_at, original.get_str("evidence").unwrap())
    );
    let stale = mongodb::bson::DateTime::from_millis(
        mongodb::bson::DateTime::now().timestamp_millis() - CLAIM_TIMEOUT_MS - 1,
    );

    let changed = receipts
        .update_one(
            filter.clone(),
            doc! {"$set": {"document_schema_version": DOCUMENT_SCHEMA_VERSION + 1}},
        )
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(changed.modified_count, 1);
    publish_unpublished(&db).await;
    assert!(lines.drain_lines().is_empty());
    assert!(!rows
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap()
        .get_bool("published")
        .unwrap());

    let restored = receipts
        .update_one(
            filter.clone(),
            doc! {"$set": {"document_schema_version": DOCUMENT_SCHEMA_VERSION}},
        )
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(restored.modified_count, 1);
    // A well-formed completed receipt at the same ID cannot attest another instant.
    let different_time = "2000-01-01T00:00:00Z";
    assert_ne!(completed_at, different_time);
    let shifted = receipts
        .update_one(
            filter.clone(),
            doc! {"$set": {"completed_at": different_time}},
        )
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(shifted.modified_count, 1);
    assert!(read_record(receipts.find_one(filter.clone()).await.unwrap().unwrap()).is_ok());
    rows.update_one(filter.clone(), doc! {"$set": {"claim.at": stale}})
        .await
        .unwrap();
    publish_unpublished(&db).await;
    assert!(lines.drain_lines().is_empty());
    assert!(!rows.find_one(filter.clone()).await.unwrap().unwrap().get_bool("published").unwrap());
    // Remove the completed receipt as the TTL monitor would.
    let expired = receipts
        .delete_one(filter.clone())
        .write_concern(WriteConcern::majority())
        .await
        .unwrap();
    assert_eq!(expired.deleted_count, 1);
    let corrupted = rows
        .update_one(
            filter.clone(),
            doc! {"$set": {COMPLETION_SHA256: "b".repeat(64), "claim.at": stale}},
        )
        .await
        .unwrap();
    assert_eq!(corrupted.modified_count, 1);
    publish_unpublished(&db).await;
    assert!(lines.drain_lines().is_empty());
    assert!(!rows
        .find_one(filter.clone())
        .await
        .unwrap()
        .unwrap()
        .get_bool("published")
        .unwrap());

    let repaired = rows
        .update_one(
            filter.clone(),
            doc! {"$set": {COMPLETION_SHA256: proof, "claim.at": stale}},
        )
        .await
        .unwrap();
    assert_eq!(repaired.modified_count, 1);
    publish_unpublished(&db).await;
    publish_unpublished(&db).await;
    let published = lines.drain_lines();
    assert_eq!(published.len(), 1);
    assert!(published[0].2.contains(&format!("receipt_id={id} ")));
    assert!(published[0]
        .2
        .ends_with(&format!("committed_at={completed_at}")));
    assert!(rows
        .find_one(filter)
        .await
        .unwrap()
        .unwrap()
        .get_bool("published")
        .unwrap());
    db.drop().await.unwrap();
}

#[test]
fn publication_requires_exact_receipt_or_retained_proof() {
    use CompletionProof as Proof;
    use CompletionPublication as Publish;
    use CompletionReceipt as Receipt;

    assert_eq!(completion_proof_kind(false, None, "checked"), Proof::Legacy);
    assert_eq!(completion_proof_kind(true, None, "checked"), Proof::Invalid);
    assert_eq!(
        completion_proof_kind(true, Some("other"), "checked"),
        Proof::Invalid
    );
    assert_eq!(
        completion_proof_kind(true, Some("checked"), "checked"),
        Proof::Exact
    );
    for (proof, receipt, expected) in [
        (Proof::Legacy, Receipt::Exact, Publish::SaveProof),
        (Proof::Legacy, Receipt::Missing, Publish::Hold),
        (Proof::Legacy, Receipt::Invalid, Publish::Hold),
        (Proof::Exact, Receipt::Exact, Publish::Emit),
        (Proof::Exact, Receipt::Missing, Publish::Emit),
        (Proof::Exact, Receipt::Invalid, Publish::Hold),
        (Proof::Invalid, Receipt::Exact, Publish::Hold),
        (Proof::Invalid, Receipt::Missing, Publish::Hold),
        (Proof::Invalid, Receipt::Invalid, Publish::Hold),
    ] {
        assert_eq!(completion_publication(proof, receipt), expected);
    }
}

#[test]
fn completion_receipt_distinguishes_absence_invalid_and_exact() {
    let id = "acd_00000000000000000000000000000000";
    let at = "2025-01-01T00:00:00Z";
    let receipt = receipt_fixture(id, at);
    assert_eq!(classify_completion_receipt(None, at), CompletionReceipt::Missing);
    assert_eq!(classify_completion_receipt(Some(receipt.clone()), at), CompletionReceipt::Exact);
    assert_eq!(
        classify_completion_receipt(Some(receipt.clone()), "2025-01-01T00:00:01Z"),
        CompletionReceipt::Invalid,
    );
    let mut noncompleted = receipt.clone();
    noncompleted.insert("status", "blocked");
    assert_eq!(classify_completion_receipt(Some(noncompleted), at), CompletionReceipt::Invalid);
    let mut unreadable = receipt;
    unreadable.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION + 1);
    assert_eq!(classify_completion_receipt(Some(unreadable), at), CompletionReceipt::Invalid);
}
