use futures_util::TryStreamExt as _;
use layer2_core::{OperationClaim, OperationReservation, OperationStore, StoreError, SubjectId};
use mongodb::{
    bson::{doc, spec::BinarySubtype, Binary, Bson, DateTime, Document},
    Client,
};
use std::time::{Duration, SystemTime};

const EXPIRY_INDEX: &str = "operation_outcome_expiry";

use cma_core_store::operation_claims::OPERATIONS;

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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable real MongoDB"]
async fn real_mongo_reserves_once_replays_and_reuses_expired_keys() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI")
        .expect("ignored test requires CHRONO_TEST_MONGODB_URI");
    let client = Client::with_uri_str(&uri).await.unwrap();
    let database_name = format!("chrono_operation_test_{}", uuid::Uuid::new_v4().simple());
    let first = crate::store::open_operation_ledger(&client, &database_name)
        .await
        .unwrap();
    let second = crate::store::open_operation_ledger(&client, &database_name)
        .await
        .unwrap();

    let indexes = client
        .database(&database_name)
        .collection::<mongodb::bson::Document>(OPERATIONS)
        .list_indexes()
        .await
        .unwrap()
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    let expiry = indexes
        .into_iter()
        .find(|index| {
            index
                .options
                .as_ref()
                .and_then(|options| options.name.as_deref())
                == Some(EXPIRY_INDEX)
        })
        .expect("named operation expiry index exists");
    assert_eq!(expiry.keys, doc! { "expires_at": 1 });
    assert_eq!(expiry.options.unwrap().expire_after, Some(Duration::ZERO));

    let future = SystemTime::now() + Duration::from_secs(120);
    let held = claim("held", 1, future);
    let (left, right) = tokio::join!(first.reserve(&held), second.reserve(&held));
    let reservations = [left.unwrap(), right.unwrap()];
    assert_eq!(
        reservations
            .iter()
            .filter(|result| matches!(result, OperationReservation::Acquired))
            .count(),
        1
    );
    assert_eq!(
        reservations
            .iter()
            .filter(|result| matches!(result, OperationReservation::Pending))
            .count(),
        1
    );

    first.complete(&held, b"created".to_vec()).await.unwrap();
    assert_eq!(
        second.reserve(&held).await.unwrap(),
        OperationReservation::Complete(b"created".to_vec())
    );
    assert_eq!(
        second.reserve(&claim("held", 2, future)).await.unwrap(),
        OperationReservation::FingerprintMismatch
    );

    let expired = claim_with_lease("expired", 3, future, Duration::ZERO);
    assert_eq!(
        first.reserve(&expired).await.unwrap(),
        OperationReservation::Acquired
    );
    first
        .complete(&expired, b"expired outcome".to_vec())
        .await
        .unwrap();
    let reusable = claim("expired", 3, future);
    assert_eq!(
        second.reserve(&reusable).await.unwrap(),
        OperationReservation::Acquired
    );
    assert!(first
        .complete(&expired, b"stale outcome".to_vec())
        .await
        .is_err());
    assert_eq!(
        second.reserve(&reusable).await.unwrap(),
        OperationReservation::Pending
    );
    second
        .complete(&reusable, b"current outcome".to_vec())
        .await
        .unwrap();

    let abandoned = claim_with_lease(
        "abandoned",
        5,
        SystemTime::UNIX_EPOCH,
        Duration::from_secs(86_400),
    );
    // Seed the stale row directly so the test covers recovery without a
    // live reservation call populating any additional fields.
    client
        .database(&database_name)
        .collection::<Document>(OPERATIONS)
        .insert_one(doc! {
            "_id": {
                "subject": abandoned.subject().as_str(),
                "operation": abandoned.operation(),
                "key": abandoned.key(),
            },
            "document_schema_version": super::super::schema::DOCUMENT_SCHEMA_VERSION,
            "claim_id": abandoned.claim_id(),
            "fingerprint": Binary {
                subtype: BinarySubtype::Generic,
                bytes: abandoned.fingerprint().to_vec(),
            },
            "outcome": Bson::Null,
            "lease_expires_at": DateTime::from_system_time(abandoned.lease_expires_at()),
            "recovery_required": false,
            "expires_at": Bson::Null,
        })
        .await
        .unwrap();
    assert_eq!(
        second.reserve(&abandoned).await.unwrap(),
        OperationReservation::RecoveryRequired
    );
    assert_eq!(
        first.reserve(&abandoned).await.unwrap(),
        OperationReservation::RecoveryRequired
    );
    first
        .complete(&abandoned, b"reconciled".to_vec())
        .await
        .unwrap();
    assert_eq!(
        second.reserve(&abandoned).await.unwrap(),
        OperationReservation::Complete(b"reconciled".to_vec())
    );

    let database = client.database(&database_name);
    crate::worker_supervision::startup_recovery_with_owned_completion(database.clone(), first)
        .await;
    database.drop().await.unwrap();
}

#[path = "operation_tests/independent_claim_owner.rs"]
mod independent_claim_owner;
