use super::super::reads::unknown;
use super::*;
use axum::{body::Body, http::Request, Extension};
use std::sync::Arc;

const BODY: &str = r#"{"name":"Fixture Agent","workspace_id":"wk_existing"}"#;

#[tokio::test]
#[ignore = "requires disposable CHRONO_TEST_MONGODB_URI"]
async fn existing_workspace_receipt_uses_the_original_lifecycle_ledger() {
    let (mut store, mut reader, today) = fixture().await;
    let owner = SubjectId::new("owner");
    let mut request = query(
        &store,
        &owner,
        Operation::AgentBootstrap,
        today,
        &"a".repeat(32),
    );
    request.idempotency_key = "opaque-workspace-fixture".into();
    request.fingerprint.digest = contract::wire_digest(BODY.as_bytes());
    request.workspace_id = Some("wk_existing".into());
    let operations = Arc::new(
        crate::store::MongoAgentLifecycleStore::open(&store.database)
            .await
            .unwrap(),
    );
    let (app, _worker_slots) = crate::agent_lifecycle::creation_test_router_with_context(
        &store.database,
        operations.clone(),
        true,
    )
    .await;
    let submit = |key: &str| {
        Request::post(Operation::AgentBootstrap.path())
            .header("content-type", "application/json")
            .header("Idempotency-Key", key)
            .body(Body::from(BODY))
            .unwrap()
    };
    let before_rollout = "opaque-before-rollout";
    let disabled: Arc<dyn Backend> = Arc::new(store.clone());
    mongo_lifecycle_route_tests::call(
        &app.clone().layer(Extension(disabled)),
        submit(before_rollout),
        StatusCode::ACCEPTED,
    )
    .await;
    assert_eq!(
        reader
            .lookup(&identity(&store, &owner, &request), &request)
            .await
            .unwrap(),
        unknown(UnknownReason::CoverageUnavailable)
    );
    store.config.workspace_receipts = true;
    reader.config.workspace_receipts = true;
    let enabled: Arc<dyn Backend> = Arc::new(store.clone());
    let receipt = mongo_lifecycle_route_tests::call(
        &app.layer(Extension(enabled)),
        submit(&request.idempotency_key),
        StatusCode::ACCEPTED,
    )
    .await;
    let id = receipt["id"].as_str().unwrap();
    let ledger = store
        .database
        .collection::<Document>(super::super::super::agent_lifecycle_operations::COLLECTION);
    let before = ledger.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    assert_eq!(
        reader
            .lookup(&identity(&store, &owner, &request), &request)
            .await
            .unwrap(),
        Outcome::WorkspaceAgent {
            operation_id: id.into(),
            status: contract::WorkspaceAgentStatus::Queued,
            agent_id: None,
        }
    );
    assert_eq!(
        ledger.find_one(doc! {"_id": id}).await.unwrap(),
        Some(before)
    );

    let lease = operations
        .claim(id)
        .await
        .unwrap()
        .unwrap()
        .lease()
        .unwrap();
    operations.succeed(&lease, "agt_fixture").await.unwrap();
    let settled = ledger.find_one(doc! {"_id": id}).await.unwrap().unwrap();
    let result = reader
        .lookup(&identity(&store, &owner, &request), &request)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(result).unwrap(),
        serde_json::json!({
            "kind": "workspace_agent", "status": "succeeded", "operation_id": id, "agent_id": "agt_fixture",
        })
    );
    assert_eq!(
        reader
            .lookup(
                &identity(&store, &SubjectId::new("another-owner"), &request),
                &request
            )
            .await
            .unwrap(),
        unknown(UnknownReason::NoDurableEvidence)
    );
    request.workspace_id = Some("wk_different".into());
    assert_eq!(
        reader
            .lookup(&identity(&store, &owner, &request), &request)
            .await,
        Err(StatusCode::CONFLICT)
    );
    request.workspace_id = Some("wk_existing".into());
    let digest = request.fingerprint.digest.clone();
    request.fingerprint.digest = contract::wire_digest(b"{}");
    assert_eq!(
        reader
            .lookup(&identity(&store, &owner, &request), &request)
            .await,
        Err(StatusCode::CONFLICT)
    );
    request.fingerprint.digest = digest;
    request.operation_id = Some("e".repeat(32));
    assert_eq!(
        reader
            .lookup(&identity(&store, &owner, &request), &request)
            .await,
        Err(StatusCode::CONFLICT)
    );
    request.operation_id = None;
    request.idempotency_key = before_rollout.into();
    assert_eq!(
        reader
            .lookup(&identity(&store, &owner, &request), &request)
            .await
            .unwrap(),
        unknown(UnknownReason::LegacyFingerprintUnavailable)
    );
    assert_eq!(
        ledger.find_one(doc! {"_id": id}).await.unwrap(),
        Some(settled)
    );
    assert_eq!(ledger.count_documents(doc! {}).await.unwrap(), 2);
    assert_eq!(
        store
            .database
            .collection::<Document>(COLLECTION)
            .count_documents(doc! {"operation": "agent_bootstrap"})
            .await
            .unwrap(),
        0
    );
    store.database.drop().await.unwrap();
}
