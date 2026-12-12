use super::*;
use layer2_core::sandbox::AgentStatus;

async fn fixture(client: &Client, name: &str) -> (Arc<MongoSandboxStore>, Sandbox, Vec<Agent>) {
    let store = open(client, name).await;
    let (parent, agents) = active_home_with_worktrees(&store, "retire").await;
    (store, parent, agents)
}

fn submission(parent: &Sandbox) -> SandboxControlSubmission {
    SandboxControlSubmission {
        sandbox_id: parent.id.clone(),
        command: SandboxControl::Retire,
        expected_revision: parent.revision,
        idempotency_key: "original-retirement".into(),
    }
}

async fn documents(
    client: &Client,
    name: &str,
) -> std::collections::BTreeMap<String, Vec<Document>> {
    let database = client.database(name);
    let mut snapshot = std::collections::BTreeMap::new();
    for collection in database.list_collection_names().await.unwrap() {
        let rows = database
            .collection::<Document>(&collection)
            .find(doc! {})
            .sort(doc! { "_id": 1 })
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        snapshot.insert(collection, rows);
    }
    snapshot
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn durable_retire_publishes_one_numbered_seal_and_replays_after_lost_commit_ack() {
    for lose_ack in [false, true] {
        exercise_retirement(lose_ack).await;
    }
}

async fn exercise_retirement(lose_ack: bool) {
    let (admin, client, name, app) = failpoint_client().await;
    let (store, parent, agents) = fixture(&client, &name).await;
    let owner = context(parent.owner.as_str());
    let (service, worker) = controls(&store);
    let record = service
        .admit(&owner, "fixture", submission(&parent))
        .await
        .unwrap();
    let id = &record.envelope.command_id;
    let before = store.owner_capacity(&parent.owner).await.unwrap();
    let result = if lose_ack {
        let configured = admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 5},
                "data": {"failCommands": ["commitTransaction"], "appName": &app,
                    "writeConcernError": {"code": 50, "codeName": "MaxTimeMSExpired",
                    "errmsg": "injected retirement acknowledgement loss"}}
            })
            .await
            .unwrap();
        let result = worker.run_one(id).await;
        let stopped = admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": "off"
            })
            .await
            .unwrap();
        assert_ne!(
            stopped.get("count"),
            configured.get("count"),
            "commit acknowledgement loss must be injected"
        );
        result
    } else {
        worker.run_one(id).await
    };
    crate::store::test_visibility::majority_barrier(&admin, &name).await;
    let peer = open(&admin, &name).await;
    let (reader, retry) = controls(&peer);
    let receipt = reader.read(&owner, "fixture", id).await.unwrap();
    let root = peer.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert!(
        matches!(receipt.status, SandboxControlStatus::Applied {
            sandbox_revision, disposition: SandboxControlDisposition::Scheduled, ..
        } if sandbox_revision == parent.revision + 1)
            && root.status == SandboxStatus::Retiring && root.retirement_released_owner_slot(),
        "fresh queued Retire must commit its receipt, numbered retirement and slot release together: {result:?}, {:?}", receipt.status
    );
    assert_eq!(
        result,
        if lose_ack {
            Err(SandboxControlError::Unavailable)
        } else {
            Ok(())
        }
    );
    assert_eq!(receipt.execution_audit.as_ref().unwrap().actor, owner.actor);
    let lease = root.in_flight_operation().unwrap();
    assert_eq!(lease.op_id, id.as_str());
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    let raw = peer
        .sandboxes
        .find_one(doc! {"_id": parent.id.as_str()})
        .await
        .unwrap()
        .unwrap();
    let seal = raw
        .get_document("retirement_seal")
        .unwrap()
        .get_document("receipt")
        .unwrap();
    assert_eq!(seal.get_str("op_id").unwrap(), id.as_str());
    assert_eq!(
        seal.get_i64("op_fence").unwrap(),
        i64::try_from(lease.op_fence).unwrap()
    );
    assert_eq!(
        peer.owner_capacity(&parent.owner)
            .await
            .unwrap()
            .retiring_released,
        before.retiring_released + 1
    );
    let events = peer.sandbox_events(&parent.id, 0, 64).await.unwrap();
    for child in &agents {
        assert_eq!(
            peer.get_agent(&child.id).await.unwrap().unwrap().status,
            AgentStatus::Deleted
        );
        assert_eq!(events.iter().filter(|e| matches!(&e.kind, layer2_core::sandbox::SandboxEventKind::AgentDeleted { agent_id } if agent_id == &child.id)).count(), 1);
    }
    let before_retry = documents(&admin, &name).await;
    retry.run_one(id).await.unwrap();
    assert_eq!(documents(&admin, &name).await, before_retry);
    assert_eq!(
        reader
            .admit(&owner, "fixture", submission(&parent))
            .await
            .unwrap(),
        receipt
    );
    assert_eq!(
        peer.sandbox_events(&parent.id, 0, 64).await.unwrap(),
        events
    );
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn durable_retire_expiry_before_receipt_commit_rolls_back_seal_children_and_slot() {
    exercise_retirement_expiry(false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn durable_retire_expiry_during_child_writes_rolls_back_seal_children_and_slot() {
    exercise_retirement_expiry(true).await;
}

async fn exercise_retirement_expiry(during_child_writes: bool) {
    let (admin, client, name, app) = failpoint_client().await;
    let (store, parent, _) = fixture(&client, &name).await;
    let (service, worker) = controls(&store);
    let mut record = service
        .admit(
            &context(parent.owner.as_str()),
            "fixture",
            submission(&parent),
        )
        .await
        .unwrap();
    record.queue_deadline = layer2_core::rfc3339_at(SystemTime::now() + Duration::from_secs(3));
    record.validate().unwrap();
    let id = &record.envelope.command_id;
    store.sandbox_controls.update_one(doc! {"_id": id.as_str()},
        doc! {"$set": {"queue_deadline": &record.queue_deadline, "record.queue_deadline": &record.queue_deadline}})
        .await.unwrap();
    let before = documents(&admin, &name).await;
    let mut delay = doc! {"appName": &app, "blockConnection": true, "blockTimeMS": 4000};
    if during_child_writes {
        delay.insert("failCommands", vec!["bulkWrite"]);
    } else {
        delay.insert("failCommands", vec!["update"]);
        delay.insert("namespace", format!("{name}.sandbox_controls"));
    }
    let configured = admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": {"times": 1},
            "data": delay
        })
        .await
        .unwrap();
    let result = worker.run_one(id).await;
    let stopped = admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": "off"
        })
        .await
        .unwrap();
    assert!(
        stopped.get("count") != configured.get("count"),
        "retirement must reach the selected write delay (child batch = {during_child_writes})"
    );
    assert_eq!(result, Err(SandboxControlError::Conflict));
    assert_eq!(
        documents(&admin, &name).await,
        before,
        "expired Retire must roll back its numbered seal, child effects, slot and receipt"
    );
    worker.run_one(id).await.unwrap();
    let receipt = store.sandbox_control(id).await.unwrap().unwrap();
    assert!(matches!(
        receipt.status,
        SandboxControlStatus::Rejected {
            reason: SandboxControlFailure::QueueExpired,
            ..
        }
    ));
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn owner_delete_replays_original_retirement_and_creates_no_durable_control() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
    };
    use layer2_core::profiles::store::InMemoryProfileStore;
    use layer2_core::sandbox::{
        HierarchyReadService, SandboxPolicy, SandboxService, WorkspaceService,
    };
    use tower::ServiceExt;

    let (client, name) = database("owner_delete_after_durable_retire").await;
    let (store, parent, agents) = fixture(&client, &name).await;
    let profiles = Arc::new(InMemoryProfileStore::default());
    let service = SandboxService::new(
        store.clone(),
        profiles.clone(),
        SandboxPolicy::default(),
        Arc::new(FixedSandboxCredentialPrerequisite::Ready),
    );
    let app = layer1_public::rest::hierarchy_router(layer1_public::rest::HierarchyState::new(
        service,
        WorkspaceService::new(store.clone(), profiles),
        HierarchyReadService::new(store.clone()),
        Arc::new(
            crate::store::operation::MongoOperationStore::open(&client, &name)
                .await
                .unwrap(),
        ),
    ));
    let mut previous = None;
    for _ in 0..2 {
        let mut request = Request::builder()
            .method("DELETE")
            .uri(format!("/api/v1/sandboxes/{}", parent.id))
            .header("idempotency-key", "original-owner-delete")
            .body(Body::empty())
            .unwrap();
        request
            .extensions_mut()
            .insert(layer1_public::AuthenticatedSubject(parent.owner.clone()));
        request
            .extensions_mut()
            .insert(context(parent.owner.as_str()).caller.authorization);
        let response = app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        assert_eq!(
            status,
            StatusCode::ACCEPTED,
            "{}",
            String::from_utf8_lossy(&body)
        );
        if let Some(first) = previous.replace(body.clone()) {
            assert_eq!(body, first);
        }
    }
    let current = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(current.status, SandboxStatus::Retiring);
    assert!(current.retirement_released_owner_slot());
    assert_eq!(current.revision, parent.revision + 1);
    let body: serde_json::Value = serde_json::from_slice(&previous.unwrap()).unwrap();
    let lease = current.in_flight_operation().unwrap();
    assert_eq!(body["lifecycle"]["operation"]["op_id"], lease.op_id);
    assert_eq!(body["lifecycle"]["result"]["operation_id"], lease.op_id);
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    for agent in agents {
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().unwrap().status,
            AgentStatus::Deleted
        );
    }
    assert_eq!(
        store
            .sandbox_controls
            .count_documents(doc! {})
            .await
            .unwrap(),
        0
    );
    client.database(&name).drop().await.unwrap();
}
