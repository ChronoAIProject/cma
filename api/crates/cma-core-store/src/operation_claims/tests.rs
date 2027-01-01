use super::*;
use layer2_core::SubjectId;
use mongodb::bson::{spec::BinarySubtype, Binary};

fn claim(key: &str, fingerprint: u8, lease_expires_at: SystemTime) -> OperationClaim {
    OperationClaim::new(
        SubjectId("subject-a".into()),
        "create-resource",
        key,
        [fingerprint; 32],
        lease_expires_at,
        Duration::from_secs(86_400),
    )
}

fn claim_with_lease(
    key: &str,
    fingerprint: u8,
    lease_expires_at: SystemTime,
    outcome_retention: Duration,
) -> OperationClaim {
    OperationClaim::new(
        SubjectId("subject-a".into()),
        "create-resource",
        key,
        [fingerprint; 32],
        lease_expires_at,
        outcome_retention,
    )
}

#[test]
fn expiry_is_limited_to_completed_outcomes() {
    let expiry = expiry_index();
    assert_eq!(expiry.keys, doc! { "expires_at": 1 });
    let options = expiry.options.unwrap();
    assert_eq!(options.expire_after, Some(Duration::ZERO));
    assert_eq!(
        options.partial_filter_expression,
        Some(doc! { "outcome": { "$type": "binData" } })
    );
}

#[test]
fn the_compound_identity_and_fingerprint_round_trip() {
    let held = claim(
        "retry-a",
        7,
        SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000),
    );
    let stored = to_doc(&held);
    assert_eq!(stored.document_schema_version, DOCUMENT_SCHEMA_VERSION);
    assert_eq!(stored.id, operation_id(&held));
    assert_eq!(stored.claim_id.as_deref(), Some(held.claim_id()));
    assert_eq!(stored.expires_at, None);
    assert_eq!(fingerprint_bytes(&stored).unwrap(), held.fingerprint());
}

#[test]
fn recovery_fence_requires_the_exact_unfinished_expired_lease() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000);
    let held = claim_with_lease(
        "stale",
        4,
        now - Duration::from_secs(1),
        Duration::from_secs(86_400),
    );
    let filter = recovery_filter(&held, now);
    assert_eq!(filter.get("_id"), Some(&id_bson(&held)));
    assert_eq!(
        filter.get("fingerprint"),
        Some(&Bson::Binary(binary(held.fingerprint().to_vec())))
    );
    assert_eq!(filter.get("outcome"), Some(&Bson::Null));
    assert!(filter.contains_key("$or"));
}

#[test]
fn live_ledger_filters_match_the_original_bson_authority() {
    let now = SystemTime::UNIX_EPOCH + Duration::from_millis(850);
    let held = claim("key-a", 7, now);
    let scope = doc! {"subject": "subject-a", "operation": "create-resource", "key": "key-a"};
    assert_eq!(
        id_filter(&held),
        doc! {"_id": scope.clone(), "document_schema_version": 1_i64},
    );
    assert_eq!(
        expired_filter(&held, now),
        doc! {
            "_id": scope.clone(), "document_schema_version": 1_i64,
            "outcome": {"$type": "binData"}, "expires_at": {"$lte": DateTime::from_millis(850)},
        },
    );
    assert_eq!(
        recovery_filter(&held, now),
        doc! {
            "_id": scope.clone(), "document_schema_version": 1_i64,
            "fingerprint": Bson::Binary(Binary { subtype: BinarySubtype::Generic, bytes: vec![7; 32] }),
            "outcome": null,
            "recovery_required": {"$ne": true},
            "$or": [
                {"lease_expires_at": {"$exists": false}},
                {"lease_expires_at": null},
                {"lease_expires_at": {"$lte": DateTime::from_millis(850)}},
            ],
        },
    );
    let (filter, change) = completion_update(&held, vec![1, 255]).unwrap();
    assert_eq!(
        filter,
        doc! {
            "_id": scope, "document_schema_version": 1_i64, "claim_id": held.claim_id(),
            "fingerprint": Bson::Binary(Binary { subtype: BinarySubtype::Generic, bytes: vec![7; 32] }),
            "outcome": null,
        },
    );
    let expiry = change
        .get_document("$set")
        .unwrap()
        .get_datetime("expires_at")
        .unwrap();
    assert_eq!(
        change,
        doc! {"$set": {
            "outcome": Bson::Binary(Binary { subtype: BinarySubtype::Generic, bytes: vec![1, 255] }),
            "recovery_required": false, "expires_at": *expiry,
        }},
    );
}
