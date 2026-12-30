use super::*;
use layer2_core::SubjectId;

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

#[path = "agreement.rs"]
mod agreement;
