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
    bson::{self, doc, DateTime, Timestamp},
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

const NAMESPACE: &str = "test";
const VERSION_BEFORE_SEND: &str = "100";

async fn admit(
    store: &MongoColdPoolRetirements,
    scope: &HomeVolumeScope,
    lease: &SweepLease,
    binding: &NativePoolBinding,
    operation: ColdPoolOperation,
    resource_version: &str,
) -> Option<(String, ColdPoolMutation)> {
    let key = store
        .admit_dispatch(
            scope,
            lease,
            binding,
            operation,
            NAMESPACE,
            resource_version,
        )
        .await
        .unwrap()?;
    let request =
        ColdPoolMutation::from_dispatch_key(binding, operation, NAMESPACE, resource_version, &key)
            .unwrap();
    Some((key, request))
}

async fn assert_persisted_dispatch(
    store: &MongoColdPoolRetirements,
    binding: &NativePoolBinding,
    original_lease: &SweepLease,
    key: &str,
    request: &ColdPoolMutation,
) {
    let row = store
        .rows
        .find_one(doc! {"_id": store.identity(binding)})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("pending_mutation").unwrap(), request.audit_id);
    assert_eq!(
        row.get_document("mutation_dispatch_keys")
            .unwrap()
            .get_str(&request.audit_id)
            .unwrap(),
        key
    );
    let attempt: super::super::journal::Attempt = bson::deserialize_from_bson(
        row.get_array("mutation_attempts")
            .unwrap()
            .last()
            .unwrap()
            .clone(),
    )
    .unwrap();
    assert_eq!(&attempt.request, request);
    assert_eq!(attempt.lease_generation, original_lease.generation);
    assert!(!attempt.settled);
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

    let (marker_key, marker) = admit(
        &store,
        &scope,
        &first,
        &binding,
        ColdPoolOperation::MarkerPatch,
        VERSION_BEFORE_SEND,
    )
    .await
    .unwrap();
    assert_persisted_dispatch(&store, &binding, &first, &marker_key, &marker).await;
    assert_eq!(marker.body["metadata"]["uid"], binding.uid);
    assert_eq!(
        marker.body["metadata"]["resourceVersion"],
        VERSION_BEFORE_SEND
    );
    assert!(admit(
        &store,
        &scope,
        &first,
        &binding,
        ColdPoolOperation::MarkerPatch,
        VERSION_BEFORE_SEND,
    )
    .await
    .is_none());
    assert!(!store.record(&row, Phase::Removing, false).await.unwrap());
    assert!(!store.marker_confirmed(&scope, &binding).await.unwrap());
    assert!(store
        .observe_mutation(&scope, &binding, &marker, response(200, Some("101")))
        .await
        .unwrap());
    assert!(store.marker_confirmed(&scope, &binding).await.unwrap());
    assert!(store.record(&row, Phase::Removing, false).await.unwrap());
    assert!(admit(
        &store,
        &scope,
        &first,
        &binding,
        ColdPoolOperation::TemplateDelete,
        VERSION_BEFORE_SEND,
    )
    .await
    .is_none());

    let (pool_key, pool) = admit(
        &store,
        &scope,
        &first,
        &binding,
        ColdPoolOperation::PoolDelete,
        "101",
    )
    .await
    .unwrap();
    assert_ne!(marker_key, pool_key);
    assert_persisted_dispatch(&store, &binding, &first, &pool_key, &pool).await;
    assert_eq!(pool.body["preconditions"]["uid"], binding.uid);
    assert_eq!(pool.body["preconditions"]["resourceVersion"], "101");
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
    for lease in [&first, &successor] {
        assert!(admit(
            &store,
            &scope,
            lease,
            &binding,
            ColdPoolOperation::PoolDelete,
            "101",
        )
        .await
        .is_none());
    }
    assert!(admit(
        &store,
        &scope,
        &successor,
        &binding,
        ColdPoolOperation::PoolDelete,
        "102",
    )
    .await
    .is_none());
    assert_persisted_dispatch(&store, &binding, &first, &pool_key, &pool).await;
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
    assert!(admit(
        &store,
        &scope,
        &successor,
        &binding,
        ColdPoolOperation::TemplateDelete,
        VERSION_BEFORE_SEND,
    )
    .await
    .is_none());
    // A late trusted response can attach across takeover without authorizing another send.
    let mut wrong_request = pool.clone();
    wrong_request.resource_version = "102".into();
    wrong_request.body["preconditions"]["resourceVersion"] = json!("102");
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
    let (rejected_key, rejected) = admit(
        &store,
        &scope,
        &lease,
        &binding,
        ColdPoolOperation::MarkerPatch,
        VERSION_BEFORE_SEND,
    )
    .await
    .unwrap();
    assert!(!store
        .observe_mutation(&scope, &binding, &rejected, response(409, None))
        .await
        .unwrap());
    let (pending_key, pending) = admit(
        &store,
        &scope,
        &lease,
        &binding,
        ColdPoolOperation::MarkerPatch,
        "102",
    )
    .await
    .unwrap();
    assert_ne!(rejected_key, pending_key);
    assert_persisted_dispatch(&store, &binding, &lease, &pending_key, &pending).await;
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
    assert!(admit(
        &store,
        &scope,
        &lease,
        &legacy,
        ColdPoolOperation::MarkerPatch,
        VERSION_BEFORE_SEND,
    )
    .await
    .is_none());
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

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn cold_journal_pending_retirement_on_final_snapshot_page_blocks_rollback() {
    use super::super::journal::Attempt;
    use layer3_adapter::agent_sandbox::ColdPoolAuditEvidence;
    use mongodb::{
        bson::{self, Document},
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
        Client,
    };
    use std::sync::{Arc, Mutex};

    let (db, store, scope) = fixture().await;
    authorization(&db, &scope, 1, "all_eligible").await;
    let original = binding();
    let attempts = (0..=100)
        .map(|index| {
            let mut binding = original.clone();
            binding.name = format!("pool-{index:03}");
            binding.uid = format!("pool-uid-{index:03}");
            let settled = index < 100;
            let attempt = Attempt {
                request: mutation(ColdPoolOperation::MarkerPatch, &binding),
                authorization_epoch: 1,
                principal: "fixture".into(),
                lease_owner: "fixture".into(),
                lease_generation: 1,
                settled,
                initial_observation: None,
                response: settled.then(|| response(200, Some("101"))),
                absence_confirmed_at: None,
            };
            (binding, attempt)
        })
        .collect::<Vec<_>>();
    let rows = attempts
        .iter()
        .map(|(binding, attempt)| {
            let mut row = doc! {
                "_id": store.identity(binding),
                "document_schema_version": VERSION,
                "lease_generation": 1_i64,
                "lease_owner": "fixture",
                "phase": if attempt.settled { "removing" } else { "marking" },
                "binding": bson::serialize_to_document(binding).unwrap(),
                "journal_version": 1_i64,
                "journal_scope": bson::serialize_to_bson(&scope).unwrap(),
                "mutation_attempts": [bson::serialize_to_document(attempt).unwrap()],
            };
            if !attempt.settled {
                row.insert("pending_mutation", &attempt.request.audit_id);
            }
            row
        })
        .collect::<Vec<Document>>();
    store.rows.insert_many(rows).await.unwrap();
    let revoked = authorization(&db, &scope, 2, "discovery").await;

    let pages = Arc::new(Mutex::new(Vec::new()));
    let observed = pages.clone();
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Succeeded(event) = event {
            if event.command_name == "getMore" {
                let cursor = event.reply.get_document("cursor").unwrap();
                observed
                    .lock()
                    .unwrap()
                    .push(cursor.get_array("nextBatch").unwrap().len());
            }
        }
    }));
    let reader_db = Client::with_options(options).unwrap().database(db.name());
    let reader = MongoColdPoolRetirements::open(&reader_db, "test");
    let held = reader
        .rollback_receipt(&scope, 2, revoked, revoked, None)
        .await
        .unwrap();
    assert!(!held.clear());
    let held = serde_json::to_value(held).unwrap();
    let resolved = held["attempts"].as_array().unwrap();
    assert_eq!(resolved.len(), 101);
    assert!(resolved[..100]
        .iter()
        .all(|attempt| attempt["resolution"] == "applied"));
    let (binding, tail) = attempts.last().unwrap();
    let request = &tail.request;
    assert_eq!(resolved[100]["audit_id"], request.audit_id);
    assert_eq!(resolved[100]["resolution"], "pending");
    assert_eq!(
        *pages.lock().unwrap(),
        [1],
        "only the pending row is on the final page"
    );

    let before = store
        .rows
        .find_one(doc! {"_id":store.identity(binding)})
        .await
        .unwrap()
        .unwrap();
    let predecessor = uuid::Uuid::new_v4().to_string();
    let original = json!({
        "apiVersion":"extensions.agents.x-k8s.io/v1beta1","kind":"SandboxWarmPool",
        "metadata":{"name":binding.name,"namespace":"test","uid":binding.uid,"resourceVersion":"100"}
    });
    let mut marked = original.clone();
    marked["metadata"]["resourceVersion"] = json!("101");
    marked["metadata"]["annotations"] = json!({"cma/native-cold-pool-retiring":"true"});
    let audit: ColdPoolAuditEvidence = serde_json::from_value(json!({
        "scope":scope, "shared_observation_domain":true,
        "completions":[{
            "auditID":predecessor,"stage":"ResponseComplete","verb":"get","requestURI":request.path,
            "user":{"username":"fixture"},"requestReceivedTimestamp":"2025-01-01T00:00:01Z",
            "stageTimestamp":"2025-01-01T00:00:02Z","responseStatus":{"code":200},"responseObject":original
        },{
            "auditID":request.audit_id,"stage":"ResponseComplete","verb":"patch","requestURI":request.path,
            "user":{"username":"fixture"},"requestReceivedTimestamp":"2025-01-01T00:00:03Z",
            "stageTimestamp":"2025-01-01T00:00:04Z","responseStatus":{"code":200},
            "requestObject":request.body,"responseObject":marked
        }],
        "attempts":[{"audit_id":request.audit_id,"predecessor":predecessor}]
    })).unwrap();
    let cleared = reader
        .rollback_receipt(&scope, 2, revoked, revoked, Some(&audit))
        .await
        .unwrap();
    assert!(cleared.clear());
    let cleared = serde_json::to_value(cleared).unwrap();
    assert_eq!(cleared["attempts"][100]["audit_id"], request.audit_id);
    assert_eq!(cleared["attempts"][100]["resolution"], "audit_applied");
    assert_eq!(*pages.lock().unwrap(), [1, 1]);
    assert_eq!(
        store
            .rows
            .find_one(doc! {"_id":store.identity(binding)})
            .await
            .unwrap()
            .unwrap(),
        before
    );
    db.drop().await.unwrap();
}
