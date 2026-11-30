use super::super::{
    mutation_mode::authority_id, MongoColdPoolRetirements, MutationMode, Phase, SweepLease,
    COLLECTION, VERSION,
};
use super::binding;
use layer3_adapter::agent_sandbox::{
    ColdPoolMutation, ColdPoolOperation, ColdPoolResponse, NativePoolBinding,
};
use layer3_adapter::HomeVolumeScope;
use mongodb::{
    bson::{doc, DateTime, Timestamp},
    Database,
};
use serde_json::json;

async fn fixture() -> (Database, MongoColdPoolRetirements, HomeVolumeScope) {
    let client = mongodb::Client::with_uri_str(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    let db = client.database(&format!("cold_journal_{}", uuid::Uuid::new_v4().simple()));
    // MongoDB cannot create this collection inside a transaction on every supported topology.
    db.create_collection(COLLECTION).await.unwrap();
    let scope = HomeVolumeScope::from_authority("fixture", &["test"]).unwrap();
    let store = MongoColdPoolRetirements::open(&db, "test");
    (db, store, scope)
}

async fn authorization(
    db: &Database,
    scope: &HomeVolumeScope,
    epoch: i64,
    mode: &str,
) -> Timestamp {
    let reply = db
        .run_command(doc! {
            "update": COLLECTION, "updates": [{
                "q": {"_id": authority_id(scope).unwrap(), "authorization_epoch": epoch - 1},
                "u": {"$set": {
                    "document_schema_version": VERSION, "authorization_epoch": epoch,
                    "collector_principal": "fixture", "journal_deployment":"test", "authorization": {"mode": mode}
                }},
                "upsert": epoch == 1,
            }], "writeConcern": {"w":"majority"}
        })
        .await
        .unwrap();
    assert!(reply.get("writeErrors").is_none(), "{reply:?}");
    assert_eq!(reply.get_i32("n").unwrap(), 1);
    reply.get_timestamp("operationTime").unwrap()
}

fn mutation(operation: ColdPoolOperation, binding: &NativePoolBinding) -> ColdPoolMutation {
    let (name, uid) = operation.name_uid(binding);
    let resource = match operation {
        ColdPoolOperation::TemplateDelete => "sandboxtemplates",
        _ => "sandboxwarmpools",
    };
    let resource_version = "100";
    ColdPoolMutation {
        audit_id: uuid::Uuid::new_v4().to_string(),
        operation,
        namespace: "test".into(),
        path: format!("/apis/extensions.agents.x-k8s.io/v1beta1/namespaces/test/{resource}/{name}"),
        resource_version: resource_version.into(),
        body: match operation {
            ColdPoolOperation::MarkerPatch => {
                json!({"metadata":{"uid":uid,"resourceVersion":resource_version,
                "annotations":{"cma/native-cold-pool-retiring":"true"}}})
            }
            _ => {
                json!({"preconditions":{"uid":uid,"resourceVersion":resource_version},"propagationPolicy":"Foreground"})
            }
        },
    }
}

fn response(status: u16, marker_rv: Option<&str>) -> ColdPoolResponse {
    ColdPoolResponse {
        status,
        audit_id_matched: true,
        body_sha256: "0".repeat(64),
        confirmed_rejection: status == 409,
        delete_acknowledged: status == 200 && marker_rv.is_none(),
        marker_resource_version: marker_rv.map(str::to_owned),
    }
}

async fn expire(store: &MongoColdPoolRetirements, lease: &SweepLease) {
    store
        .rows
        .update_one(
            doc! {"_id": &lease.id},
            doc! {"$set": {
                "lease_until":DateTime::from_millis(0), "due_at":DateTime::from_millis(0)
            }},
        )
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_journal_fences_each_wire_send_and_blocks_rollback_on_a_lost_acknowledgement() {
    let (db, store, scope) = fixture().await;
    assert_eq!(
        store.mutation_mode(Some(&scope)).await.unwrap(),
        MutationMode::Discovery {}
    );
    let start = authorization(&db, &scope, 1, "all_eligible").await;
    let binding = binding();
    let first = store.claim_sweep().await.unwrap().unwrap();
    let row = store
        .claim_retirement(&first, &binding)
        .await
        .unwrap()
        .unwrap();

    let marker = mutation(ColdPoolOperation::MarkerPatch, &binding);
    assert!(store
        .authorize_mutation(&scope, &first, &binding, &marker)
        .await
        .unwrap());
    assert!(!store
        .authorize_mutation(&scope, &first, &binding, &marker)
        .await
        .unwrap());
    assert!(!store.record(&row, Phase::Removing, false).await.unwrap());
    assert!(!store.marker_confirmed(&scope, &binding).await.unwrap());
    assert!(store
        .observe_mutation(&scope, &binding, &marker, response(200, Some("101")))
        .await
        .unwrap());
    assert!(store.marker_confirmed(&scope, &binding).await.unwrap());
    assert!(store.record(&row, Phase::Removing, false).await.unwrap());
    let template = mutation(ColdPoolOperation::TemplateDelete, &binding);
    assert!(!store
        .authorize_mutation(&scope, &first, &binding, &template)
        .await
        .unwrap());

    let pool = mutation(ColdPoolOperation::PoolDelete, &binding);
    assert!(store
        .authorize_mutation(&scope, &first, &binding, &pool)
        .await
        .unwrap());
    let inconclusive = response(504, None);
    assert!(!store
        .observe_mutation(&scope, &binding, &pool, inconclusive.clone())
        .await
        .unwrap());
    let mut duplicate_observation = inconclusive.clone();
    duplicate_observation.body_sha256 = "1".repeat(64);
    assert!(!store
        .observe_mutation(&scope, &binding, &pool, duplicate_observation)
        .await
        .unwrap());
    expire(&store, &first).await;
    let successor = store.claim_sweep().await.unwrap().unwrap();
    assert!(store
        .claim_retirement(&successor, &binding)
        .await
        .unwrap()
        .is_some());
    assert!(!store
        .authorize_mutation(&scope, &first, &binding, &pool)
        .await
        .unwrap());
    assert!(!store
        .authorize_mutation(
            &scope,
            &successor,
            &binding,
            &mutation(ColdPoolOperation::PoolDelete, &binding)
        )
        .await
        .unwrap());
    assert!(!store
        .confirm_absence(&scope, &binding, ColdPoolOperation::PoolDelete)
        .await
        .unwrap());

    let revoked = authorization(&db, &scope, 2, "discovery").await;
    assert!(store
        .rollback_receipt(&scope, 2, revoked, start, None)
        .await
        .is_err());
    let receipt = store
        .rollback_receipt(&scope, 2, revoked, revoked, None)
        .await
        .unwrap();
    assert!(!receipt.clear());
    let receipt = serde_json::to_value(receipt).unwrap();
    assert_eq!(receipt["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(receipt["attempts"][1]["audit_id"], pool.audit_id);
    assert_eq!(receipt["attempts"][1]["resolution"], "pending");
    assert_eq!(
        receipt["attempts"][1]["initial_observation_sha256"],
        inconclusive.body_sha256
    );
    assert!(!store
        .authorize_mutation(&scope, &successor, &binding, &template)
        .await
        .unwrap());
    // A late trusted response can attach across takeover without authorizing another send.
    let mut wrong_request = pool.clone();
    wrong_request.resource_version = "101".into();
    wrong_request.body["preconditions"]["resourceVersion"] = json!("101");
    assert!(!store
        .observe_mutation(&scope, &binding, &wrong_request, response(200, None))
        .await
        .unwrap());
    assert!(!store
        .confirm_absence(&scope, &binding, ColdPoolOperation::PoolDelete)
        .await
        .unwrap());
    assert!(store
        .observe_mutation(&scope, &binding, &pool, response(200, None))
        .await
        .unwrap());
    assert!(!store
        .observe_mutation(&scope, &binding, &pool, response(200, None))
        .await
        .unwrap());
    assert!(store
        .confirm_absence(&scope, &binding, ColdPoolOperation::PoolDelete)
        .await
        .unwrap());
    let now = db
        .run_command(doc! {"ping":1})
        .await
        .unwrap()
        .get_timestamp("operationTime")
        .unwrap();
    let receipt = store
        .rollback_receipt(&scope, 2, revoked, now, None)
        .await
        .unwrap();
    assert!(receipt.clear());
    let receipt = serde_json::to_value(receipt).unwrap();
    assert_eq!(
        receipt["attempts"][1]["initial_observation_sha256"],
        inconclusive.body_sha256
    );
    assert_eq!(receipt["attempts"][1]["resolution"], "applied");
    authorization(&db, &scope, 3, "all_eligible").await;
    authorization(&db, &scope, 4, "discovery").await;
    assert!(store
        .rollback_receipt(&scope, 2, revoked, now, None)
        .await
        .is_err());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_journal_holds_lost_marker_and_prejournal_rows() {
    let (db, store, scope) = fixture().await;
    authorization(&db, &scope, 1, "all_eligible").await;
    let lease = store.claim_sweep().await.unwrap().unwrap();
    let binding = binding();
    let row = store
        .claim_retirement(&lease, &binding)
        .await
        .unwrap()
        .unwrap();
    let rejected = mutation(ColdPoolOperation::MarkerPatch, &binding);
    assert!(store
        .authorize_mutation(&scope, &lease, &binding, &rejected)
        .await
        .unwrap());
    assert!(!store
        .observe_mutation(&scope, &binding, &rejected, response(409, None))
        .await
        .unwrap());
    let pending = mutation(ColdPoolOperation::MarkerPatch, &binding);
    assert!(store
        .authorize_mutation(&scope, &lease, &binding, &pending)
        .await
        .unwrap());
    assert!(!store
        .observe_mutation(&scope, &binding, &rejected, response(200, Some("101")))
        .await
        .unwrap());

    let mut legacy = binding.clone();
    legacy.uid = "legacy-original".into();
    store
        .claim_retirement(&lease, &legacy)
        .await
        .unwrap()
        .unwrap();
    store
        .rows
        .update_one(
            doc! {"_id": store.identity(&legacy)},
            doc! {
                "$unset": {"journal_version":"", "mutation_attempts":""},
            },
        )
        .await
        .unwrap();
    assert!(!store
        .authorize_mutation(
            &scope,
            &lease,
            &legacy,
            &mutation(ColdPoolOperation::MarkerPatch, &legacy)
        )
        .await
        .unwrap());
    assert!(!store.record(&row, Phase::Removing, false).await.unwrap());
    let revoked = authorization(&db, &scope, 2, "discovery").await;
    let receipt = store
        .rollback_receipt(&scope, 2, revoked, revoked, None)
        .await
        .unwrap();
    assert!(!receipt.clear());
    let receipt = serde_json::to_value(receipt).unwrap();
    assert_eq!(receipt["legacy_rows"], 1);
    assert_eq!(receipt["attempts"][0]["resolution"], "rejected");
    assert_eq!(receipt["attempts"][1]["resolution"], "pending");
    db.drop().await.unwrap();
}
