use super::health;
use crate::{
    config::configured_fixture,
    store::{MongoStores, RetiredCheckpointStorage},
    worker_supervision::Workers,
};
use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Router,
};
use layer2_core::{SubjectId, UserDirectoryStore};
use mongodb::{
    bson::{doc, Document},
    options::ClientOptions,
    Client, Database,
};
use serde_json::Value;
use std::{sync::Arc, time::Duration};
use tower::ServiceExt;

async fn get(router: &Router, path: &str) -> axum::response::Response {
    router
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn readiness(router: &Router) -> (StatusCode, Value) {
    let response = get(router, "/ready").await;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn next_readiness(router: &Router, previous: &Value) -> (StatusCode, Value) {
    wait_for_readiness(router, |_, body| {
        let checked_at = body["dependency"]["checked_at"].as_str();
        checked_at.is_some() && checked_at != previous["dependency"]["checked_at"].as_str()
    })
    .await
}

async fn wait_for_readiness(
    router: &Router,
    matches: impl Fn(StatusCode, &Value) -> bool,
) -> (StatusCode, Value) {
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            let (status, body) = readiness(router).await;
            if matches(status, &body) {
                return (status, body);
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("readiness did not publish a completed Mongo check")
}

async fn has_current_op(control: &Database, filter: Document) -> bool {
    control
        .aggregate([
            doc! {"$currentOp": {"idleConnections": true}},
            doc! {"$match": filter},
            doc! {"$limit": 1},
        ])
        .await
        .unwrap()
        .advance()
        .await
        .unwrap()
}

async fn arm_failpoint(
    control: &Database,
    mode: impl Into<mongodb::bson::Bson>,
    data: Document,
) -> i64 {
    let armed = control
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": mode.into(), "data": data})
        .await
        .unwrap();
    armed
        .get_i64("count")
        .or_else(|_| armed.get_i32("count").map(i64::from))
        .expect("failpoint match count")
}

async fn wait_for_failpoint(control: &Database, count: i64) {
    control
        .run_command(doc! {
            "waitForFailPoint": "failCommand",
            "timesEntered": count + 1,
            "maxTimeMS": 3_000,
        })
        .await
        .expect("the targeted command must reach MongoDB");
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable loopback replica set"]
async fn readiness_remains_healthy_with_full_application_pool() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable Mongo URI");
    let mut target = url::Url::parse(&uri).expect("single loopback Mongo endpoint");
    assert_eq!(target.scheme(), "mongodb");
    assert_eq!(target.host_str(), Some("127.0.0.1"));
    assert!(target.port().is_some() && target.username().is_empty() && target.password().is_none());
    assert!(target
        .query_pairs()
        .any(|(k, v)| k == "directConnection" && v == "true"));
    let id = format!("cma_ready_{}", uuid::Uuid::new_v4().simple());
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let control = admin.database("admin");
    target
        .query_pairs_mut()
        .append_pair("maxPoolSize", "1")
        .append_pair("appName", &id);
    let config = configured_fixture(&[
        ("CHRONO_MONGODB_URI", target.as_str()),
        ("CHRONO_MONGODB_DATABASE", &id),
        ("CHRONO_DEPLOYMENT_ID", &id),
    ])
    .unwrap();
    // Distinguish the two clients in $currentOp so shutdown can be observed.
    let application_name = format!("{id}_app");
    let mut options = ClientOptions::parse(&config.mongodb_uri).await.unwrap();
    options.app_name = Some(application_name.clone());
    let application = Client::with_options(options).unwrap();
    let stores = Arc::new(
        MongoStores::open(
            application,
            &config.mongodb_database,
            &config.deployment_id,
            &config.auth_encryption_key,
            config.activity_retention,
            Arc::new(RetiredCheckpointStorage),
            (&config.runtime.sandbox_image, None),
        )
        .await
        .unwrap(),
    );
    let workers = Workers::new();
    for worker in workers.snapshot() {
        let activity = workers.get(worker.worker);
        activity.scheduled();
        activity.waiting(Duration::from_secs(60), "idle_scan");
    }
    let router = health(&stores, &workers, &config).await.unwrap();
    let (status, healthy) = next_readiness(&router, &Value::Null).await;
    assert_eq!(status, StatusCode::OK, "initial readiness: {healthy}");

    let subject = SubjectId::new("pool-holder");
    let count = arm_failpoint(
        &control,
        doc! {"times": 1},
        doc! {
            "appName": &application_name,
            "failCommands": ["find"],
            "namespace": format!("{id}.users"),
            "blockConnection": true,
            "blockTimeMS": 12_000,
        },
    )
    .await;
    let users = stores.users.clone();
    let held_subject = subject.clone();
    let holder = tokio::spawn(async move { users.user(&held_subject).await });
    wait_for_failpoint(&control, count).await;

    let (_, previous) = readiness(&router).await;
    let (first_status, first_saturated) = next_readiness(&router, &previous).await;
    // The first sample could have been in flight when the holder entered.
    // The next check starts after it completes and must also finish before release.
    let (status, saturated) = next_readiness(&router, &first_saturated).await;
    let completed_while_full = has_current_op(
        &control,
        doc! {"clientMetadata.application.name": &application_name, "command.find": "users"},
    )
    .await;
    let liveness = get(&router, "/livez").await.status();
    tokio::time::timeout(Duration::from_secs(14), holder)
        .await
        .expect("the held application read must finish")
        .unwrap()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), stores.users.user(&subject))
        .await
        .expect("the application pool must accept work after release")
        .unwrap();
    let (_, previous) = readiness(&router).await;
    let (recovered, recovered_body) = next_readiness(&router, &previous).await;

    let database = admin.database(&id);
    let settings = database.collection::<Document>("platform_settings");
    let incomplete = doc! {"_id": "billing-authority-state-v1"};
    settings.insert_one(incomplete.clone()).await.unwrap();
    let (incompatible, incompatible_body) = wait_for_readiness(&router, |status, body| {
        status == StatusCode::SERVICE_UNAVAILABLE && body["dependency"]["reason"] == "unavailable"
    })
    .await;
    settings.delete_one(incomplete).await.unwrap();
    let (restored, restored_body) =
        wait_for_readiness(&router, |status, _| status == StatusCode::OK).await;

    arm_failpoint(
        &control,
        "alwaysOn",
        doc! {"appName": &id, "failCommands": ["ping"], "closeConnection": true},
    )
    .await;
    let (disconnected, disconnected_body) = wait_for_readiness(&router, |status, body| {
        status == StatusCode::SERVICE_UNAVAILABLE && body["reason"] == "store"
    })
    .await;
    let liveness_without_mongo = get(&router, "/livez").await.status();
    control
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    let (reconnected, reconnected_body) =
        wait_for_readiness(&router, |status, _| status == StatusCode::OK).await;

    let count = arm_failpoint(
        &control,
        doc! {"times": 1},
        doc! {
            "appName": &id,
            "failCommands": ["ping"],
            "blockConnection": true,
            "blockTimeMS": 2_000,
        },
    )
    .await;
    wait_for_failpoint(&control, count).await;
    let readiness_connection = doc! {"clientMetadata.application.name": &id};
    assert!(has_current_op(&control, readiness_connection.clone()).await);
    drop(router);
    tokio::time::timeout(Duration::from_secs(6), async {
        while has_current_op(&control, readiness_connection.clone()).await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("dropping the router must close readiness client connections");
    assert!(
        has_current_op(
            &control,
            doc! {"clientMetadata.application.name": &application_name}
        )
        .await
    );
    drop(stores);
    database.drop().await.unwrap();
    admin.shutdown().await;

    assert!(
        completed_while_full,
        "the Mongo result must be sampled while the pool is full"
    );
    assert_eq!(first_status, StatusCode::OK, "{first_saturated}");
    assert_eq!(
        status,
        StatusCode::OK,
        "readiness on a full application pool: {saturated}"
    );
    assert!(saturated["dependency"]["reason"].is_null(), "{saturated}");
    assert_eq!(liveness, StatusCode::OK);
    assert_eq!(recovered, StatusCode::OK, "{recovered_body}");
    assert_eq!(
        incompatible,
        StatusCode::SERVICE_UNAVAILABLE,
        "{incompatible_body}"
    );
    assert_eq!(incompatible_body["reason"], "store");
    assert_eq!(incompatible_body["dependency"]["reason"], "unavailable");
    assert_eq!(restored, StatusCode::OK, "{restored_body}");
    assert_eq!(
        disconnected,
        StatusCode::SERVICE_UNAVAILABLE,
        "{disconnected_body}"
    );
    assert_eq!(liveness_without_mongo, StatusCode::OK);
    assert_eq!(reconnected, StatusCode::OK, "{reconnected_body}");
}
