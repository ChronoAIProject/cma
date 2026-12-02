use super::*;
use contract::{Algorithm, RequestFingerprint, UnknownReason};
use layer2_core::sandbox::store::{SandboxAdmission, SandboxAdmissionName, SandboxAdmissionStore};

#[path = "mongo_lifecycle_diagnostics_tests.rs"]
mod mongo_lifecycle_diagnostics_tests;
#[path = "mongo_lifecycle_route_tests.rs"]
mod mongo_lifecycle_route_tests;
#[path = "mongo_lookup_tests.rs"]
mod mongo_lookup_tests;
#[path = "mongo_workspace_receipt_tests.rs"]
mod mongo_workspace_receipt_tests;

const DAY_MS: i64 = 86_400_000;

async fn fixture() -> (CreationOutcomes, CreationOutcomes, i64) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable local replica set");
    let first = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let second = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let name = format!("cma_creation_fixture_{}", uuid::Uuid::new_v4().simple());
    let database = first.database(&name);
    let today = DateTime::now().timestamp_millis().div_euclid(DAY_MS);
    let config = CreationOutcomesConfig {
        deployment: "d".repeat(64),
        epoch: "e".repeat(32),
        first_day: today - 3,
        legacy_custody: true,
        terminal_settlement: true,
        validation_settlement: false,
        workspace_receipts: false,
    };
    let id = format!("coverage:{}:{}", config.deployment, config.epoch);
    database.collection::<Document>(COLLECTION).insert_one(doc! {
        "_id":id,"document_schema_version":VERSION,"first_day":config.first_day,"closed_day":config.first_day - 1,"admissions":0_i64,
    }).await.unwrap();
    let left = CreationOutcomes::open(database, config.clone())
        .await
        .unwrap();
    let right = CreationOutcomes::open(second.database(&name), config)
        .await
        .unwrap();
    (left, right, today)
}

fn identity<'a>(
    store: &'a CreationOutcomes,
    owner: &'a SubjectId,
    request: &'a LookupRequest,
) -> Identity<'a> {
    request.identity(owner, store.deployment()).unwrap()
}

fn query(
    store: &CreationOutcomes,
    owner: &SubjectId,
    operation: Operation,
    day: i64,
    nonce: &str,
) -> LookupRequest {
    let day = day.to_string();
    let digest = contract::wire_digest(b"{ }");
    let deployment = store.deployment();
    let epoch = &store.config.epoch;
    let binding = contract::hash_fields(&[
        "cma-creation-key-v1",
        epoch,
        &day,
        nonce,
        owner.as_str(),
        deployment,
        "POST",
        operation.path(),
        &digest,
    ]);
    LookupRequest {
        version: 1,
        deployment: deployment.into(),
        method: "POST".into(),
        path: operation.path().into(),
        idempotency_key: format!("cma1.{epoch}.{day}.{nonce}.{binding}"),
        fingerprint: RequestFingerprint {
            algorithm: Algorithm::NyxidWire,
            digest,
        },
        claim_id: None,
        operation_id: None,
        workspace_id: None,
    }
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn closed_miss_is_immutable_and_cannot_be_admitted_by_another_client() {
    let (store, other, today) = fixture().await;
    let owner = SubjectId::new("fixture-owner");
    let request = query(
        &store,
        &owner,
        Operation::Sandbox,
        today - 2,
        &"1".repeat(32),
    );
    let original = identity(&store, &owner, &request);
    assert!(matches!(
        store.lookup(&original, &request).await.unwrap(),
        Outcome::Unknown {
            reason: UnknownReason::CoverageUnavailable
        }
    ));
    store.close_elapsed_days().await.unwrap();
    let terminal = other.lookup(&original, &request).await.unwrap();
    assert!(matches!(terminal, Outcome::NeverReceived { .. }));
    assert!(matches!(
        other.begin(&original).await.unwrap(),
        Begin::Closed
    ));
    store.close_elapsed_days().await.unwrap();
    assert_eq!(store.lookup(&original, &request).await.unwrap(), terminal);
    assert_eq!(
        store
            .records
            .count_documents(doc! {"owner":owner.as_str()})
            .await
            .unwrap(),
        0
    );
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn exact_sandbox_transaction_and_refusal_contend_on_one_durable_generation() {
    let (store, other, today) = fixture().await;
    let owner = SubjectId::new("owner");
    let mongo =
        crate::store::MongoSandboxStore::open(store.database.client(), store.database.name())
            .await
            .unwrap();
    let mut mongo = mongo;
    mongo.creation_writer_epoch = Some(store.config.epoch.clone());
    let request = query(&store, &owner, Operation::Sandbox, today, &"2".repeat(32));
    let original = identity(&store, &owner, &request);
    let Begin::Acquired(fence) = store.begin(&original).await.unwrap() else {
        panic!("first writer must acquire")
    };
    assert!(matches!(
        other.begin(&original).await.unwrap(),
        Begin::Existing { .. }
    ));
    assert!(matches!(
        other.lookup(&original, &request).await.unwrap(),
        Outcome::InProgress { .. }
    ));
    let mut sandbox =
        super::super::sandbox_admission_mongo_integration_tests::sandbox("sbx_evidence", "unused");
    sandbox.origin = layer2_core::sandbox::SandboxOrigin::Manual;
    let mut admission = SandboxAdmission::new(
        sandbox,
        SandboxAdmissionName::Allocate("trigger-research".into()),
        10,
        layer2_core::now_rfc3339(),
    )
    .unwrap();
    admission.creation_fence = Some(fence.clone());
    let (creation, refused) = tokio::join!(
        mongo.admit_sandbox(admission.clone()),
        other.refuse_direct(&owner, &fence, RefusalCode::SandboxLimitReached)
    );
    let proof = other.lookup(&original, &request).await.unwrap();
    match (creation, refused.unwrap(), proof) {
        (Ok(_), false, Outcome::Created { sandbox_id, .. }) => {
            assert_eq!(sandbox_id, "sbx_evidence")
        }
        (
            Err(_),
            true,
            Outcome::Refused {
                code: RefusalCode::SandboxLimitReached,
                ..
            },
        ) => {}
        _ => panic!("the committed effect and refusal must exclude each other"),
    }
    assert!(mongo.admit_sandbox(admission).await.is_err());
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn legacy_receipt_requires_original_generation_owner_and_live_bounded_evidence() {
    use mongodb::bson::{spec::BinarySubtype, Binary};
    use sha2::{Digest, Sha256};

    let (store, other, _) = fixture().await;
    let owner = SubjectId::new("receipt-owner");
    let foreign = SubjectId::new("foreign-owner");
    let key = "legacy-fixture";
    let claim = "4".repeat(32);
    let fingerprint = Sha256::digest(b"{ }");
    let mut request = LookupRequest {
        version: 1,
        deployment: store.deployment().to_owned(),
        method: "POST".into(),
        path: Operation::Sandbox.path().into(),
        idempotency_key: key.into(),
        fingerprint: RequestFingerprint {
            algorithm: Algorithm::Sha256Wire,
            digest: format!("{fingerprint:x}"),
        },
        claim_id: Some(claim.clone()),
        operation_id: None,
        workspace_id: None,
    };
    let id = doc! {"subject":owner.as_str(), "operation":"sandbox:create", "key":key};
    let claims = store
        .database
        .collection::<Document>(super::super::operation::OPERATIONS);
    let response = serde_json::to_vec(&serde_json::json!({
        "status":201, "headers":[],
        "body":serde_json::to_vec(&serde_json::json!({"id":"sbx_legacy","owner":owner.as_str()})).unwrap(),
    })).unwrap();
    claims
        .insert_one(doc! {
            "_id": id.clone(), "document_schema_version":VERSION, "claim_id": &claim,
            "fingerprint": Binary {subtype:BinarySubtype::Generic, bytes:fingerprint.to_vec()},
            "outcome": Binary {subtype:BinarySubtype::Generic, bytes:response},
            "expires_at":DateTime::from_millis(DateTime::now().timestamp_millis()+120_000),
        })
        .await
        .unwrap();
    assert!(matches!(
        other
            .lookup(&identity(&store, &owner, &request), &request)
            .await
            .unwrap(),
        Outcome::Created { .. }
    ));
    assert!(matches!(
        other
            .lookup(&identity(&store, &foreign, &request), &request)
            .await
            .unwrap(),
        Outcome::Unknown {
            reason: UnknownReason::NoDurableEvidence
        }
    ));
    request.claim_id = Some("5".repeat(32));
    assert_eq!(
        other
            .lookup(&identity(&store, &owner, &request), &request)
            .await,
        Err(StatusCode::CONFLICT)
    );
    request.claim_id = None;
    assert!(matches!(
        other
            .lookup(&identity(&store, &owner, &request), &request)
            .await
            .unwrap(),
        Outcome::Unknown {
            reason: UnknownReason::GenerationAmbiguous
        }
    ));
    request.claim_id = Some(claim);
    claims
        .update_one(
            doc! {"_id":id.clone()},
            doc! {"$set":{"outcome":Binary {subtype:BinarySubtype::Generic,bytes:vec![0;65_537]}}},
        )
        .await
        .unwrap();
    assert!(matches!(
        other
            .lookup(&identity(&store, &owner, &request), &request)
            .await
            .unwrap(),
        Outcome::Unknown {
            reason: UnknownReason::RecoveryRequired
        }
    ));
    claims
        .update_one(
            doc! {"_id":id},
            doc! {"$set":{"expires_at":DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    assert!(matches!(
        other
            .lookup(&identity(&store, &owner, &request), &request)
            .await
            .unwrap(),
        Outcome::Unknown {
            reason: UnknownReason::NoDurableEvidence
        }
    ));
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn closure_waits_for_an_admitted_writer_and_a_closed_key_cannot_start() {
    let (left, right, today) = fixture().await;
    let owner = SubjectId::new("race-owner");
    let request = query(&left, &owner, Operation::Sandbox, today, &"7".repeat(32));
    let original = identity(&left, &owner, &request);
    let mut writer = left.database.client().start_session().await.unwrap();
    transaction::start_transaction(&mut writer).await.unwrap();
    let result = left
        .begin_transaction(&original, &mut writer)
        .await
        .ok()
        .unwrap();
    assert!(matches!(result, Begin::Acquired(_)));

    // Force this fixture's day boundary while the first-admission transaction
    // still owns the same document. The production tick uses this same write.
    let mut closer = tokio::spawn({
        let right = right.clone();
        async move {
            right.records.update_one(doc! {"_id": format!("coverage:{}:{}",right.config.deployment,right.config.epoch)},
                doc! {"$max":{"closed_day":today}}).await.unwrap();
        }
    });
    assert!(
        tokio::time::timeout(Duration::from_millis(100), &mut closer)
            .await
            .is_err()
    );
    assert!(matches!(
        transaction::commit_transaction(&mut writer).await,
        transaction::CommitOutcome::Committed
    ));
    closer.await.unwrap();
    assert!(matches!(
        right.lookup(&original, &request).await.unwrap(),
        Outcome::InProgress { .. }
    ));

    let missed = query(&left, &owner, Operation::Sandbox, today, &"8".repeat(32));
    let missed = identity(&left, &owner, &missed);
    assert!(matches!(right.begin(&missed).await.unwrap(), Begin::Closed));
    left.database.drop().await.unwrap();
}

// Keep the existing test name stable for the Mongo contract partitions.
include!("mongo_lifecycle_wire_tests.rs");

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn expired_covered_submission_publishes_stable_terminal_evidence() {
    let (store, other, today) = fixture().await;
    let owner = SubjectId::new("fixture-owner");
    let request = query(
        &store,
        &owner,
        Operation::AgentBootstrap,
        today,
        &"9".repeat(32),
    );
    let identity = identity(&store, &owner, &request);
    let Begin::Acquired(fence) = store.begin(&identity).await.unwrap() else {
        panic!("fixture admission missing")
    };
    store
        .records
        .update_one(
            doc! {"_id":&fence.record_id},
            doc! {"$set":{"lease_until":DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    for i in 0..32 {
        store
            .records
            .insert_one(doc! {
                "_id":format!("malformed-{i}"), "document_schema_version":VERSION,
                "deployment":&store.config.deployment,"epoch":&store.config.epoch,
                "operation":"agent_bootstrap","owner":"fixture-owner","identity":"invalid",
                "generation":"invalid","state":{"kind":"pending"},
                "lease_until":DateTime::from_millis(-1000)
            })
            .await
            .unwrap();
    }
    for _ in 0..32 {
        store
            .records
            .insert_one(doc! {
                "_id":mongodb::bson::oid::ObjectId::new(), "document_schema_version":VERSION,
                "deployment":&store.config.deployment,"epoch":&store.config.epoch,
                "operation":"agent_bootstrap","owner":"fixture-owner","identity":"a".repeat(64),
                "generation":"b".repeat(32),"state":{"kind":"pending"},
                "lease_until":DateTime::from_millis(-2000)
            })
            .await
            .unwrap();
    }
    let (left, right) = tokio::join!(
        store.settle_expired_unlinked(),
        other.settle_expired_unlinked()
    );
    left.unwrap();
    right.unwrap();
    let proof = other.lookup(&identity, &request).await.unwrap();
    assert!(matches!(
        proof,
        Outcome::Refused {
            code: RefusalCode::CreationExpired,
            operation_id: None,
            ..
        }
    ));
    assert_eq!(proof, store.lookup(&identity, &request).await.unwrap());
    assert!(matches!(
        store.begin(&identity).await.unwrap(),
        Begin::Existing { .. }
    ));
    store.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn startup_document_containment_keeps_malformed_coverage_read_only() {
    let (store, _, today) = fixture().await;
    let id = format!(
        "coverage:{}:{}",
        store.config.deployment, store.config.epoch
    );
    let key = doc! {"_id":id};
    store
        .records
        .update_one(
            key.clone(),
            doc! {"$set":{"first_day":today-1, "admissions":"invalid"}},
        )
        .await
        .unwrap();
    let original = store.records.find_one(key.clone()).await.unwrap().unwrap();
    assert!(
        CreationOutcomes::open(store.database.clone(), store.config.clone())
            .await
            .is_err()
    );
    let reopened =
        CreationOutcomes::open_with_containment(store.database.clone(), store.config.clone(), true)
            .await
            .unwrap();
    assert!(reopened.coverage_held);
    reopened.close_elapsed_days().await.unwrap();
    let mut session = store.database.client().start_session().await.unwrap();
    assert!(reopened
        .admit_day(today, &mut session)
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.records.find_one(key).await.unwrap(), Some(original));
    store.database.drop().await.unwrap();
}
