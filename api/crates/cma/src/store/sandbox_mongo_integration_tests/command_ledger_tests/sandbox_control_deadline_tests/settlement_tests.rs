use super::*;
use crate::sandbox::worker::fenced_timeout::Confirmed;
use crate::store::sandbox_mongo_integration_tests::sandbox_lifecycle_tests::{
    commit_tests::{pause_context, publish_pause},
    failed_result_tests::{keyed_call, router_with_operations},
};
use axum::http::{Method, StatusCode};
use layer2_core::sandbox::store::SandboxEventStore;
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use std::sync::{mpsc, Mutex};
use tokio::sync::oneshot;

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn fresh_pause_response_keeps_admission_when_the_worker_settles_before_projection() {
    let (client, name) = database("pause_response").await;
    let store = retained::open(&client, &name).await;
    let parent = MongoSandboxStore::retained_pause_fixture_sandbox();
    store.create_sandbox(parent.clone()).await.unwrap();
    let owner = context(parent.owner.as_str());
    let (service, worker) = retained::controls(&store);
    let submission = SandboxControlSubmission {
        sandbox_id: parent.id.clone(),
        command: SandboxControl::Pause,
        expected_revision: parent.revision,
        idempotency_key: "issued".into(),
    };
    let queued = service
        .admit(&owner, "fixture", submission.clone())
        .await
        .unwrap();
    assert_eq!(
        service
            .read(&owner, "fixture", &queued.envelope.command_id)
            .await
            .unwrap(),
        queued
    );
    let original = SandboxLifecycleResult::queued_control(&queued, SystemTime::now()).unwrap();
    let id = &queued.envelope.command_id;

    // Exercise the real issuance and acquisition clocks on opposite sides of a second.
    let next_second = SystemTime::UNIX_EPOCH
        + Duration::from_secs(layer2_core::seconds_from_rfc3339(&queued.admitted_at).unwrap() + 1);
    tokio::time::sleep(
        next_second
            .duration_since(SystemTime::now())
            .unwrap_or_default(),
    )
    .await;
    worker.run_one(id).await.unwrap();
    let applied = service.read(&owner, "fixture", id).await.unwrap();
    assert!(
        matches!(&applied.status, SandboxControlStatus::Applied { at, disposition: SandboxControlDisposition::Scheduled, sandbox_revision }
        if at > &queued.admitted_at && *sandbox_revision == parent.revision + 1)
    );
    let moving = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    let lease = moving.in_flight_operation().unwrap();
    assert_eq!(lease.op_id, id.as_str());
    let operations = Arc::new(
        crate::store::MongoOperationStore::open_for_test(&client, &name)
            .await
            .unwrap(),
    );
    let app = router_with_operations(store.clone(), operations.clone());
    let path = format!("/api/v1/sandboxes/{}", parent.id);
    let pause = format!("{path}/pause");
    let send = |app, key| {
        keyed_call(
            app,
            &pause,
            Method::POST,
            parent.owner.as_str(),
            key,
            StatusCode::ACCEPTED,
        )
    };
    let detail = keyed_call(
        &app,
        &path,
        Method::GET,
        parent.owner.as_str(),
        "read",
        StatusCode::OK,
    )
    .await;
    let first = send(&app, "first").await;
    let expected = serde_json::to_value(original).unwrap();
    for field in ["operation_id", "started_at", "result_due_at"] {
        assert_eq!(detail["lifecycle"]["result"][field], expected[field]);
        assert_eq!(first["lifecycle"]["result"][field], expected[field]);
    }

    // An AlreadyScheduled join finishes its read-only transaction with an abort.
    // Hold only that caller's reply while a separate store publishes Paused.
    let (captured_tx, captured_rx) = oneshot::channel();
    let (resume_tx, resume_rx) = mpsc::channel();
    let barrier = Mutex::new(Some((captured_tx, resume_rx)));
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if matches!(event, CommandEvent::Succeeded(event) if event.command_name == "abortTransaction")
        {
            if let Some((captured, resume)) = barrier.lock().unwrap().take() {
                captured.send(()).unwrap();
                resume.recv_timeout(Duration::from_secs(3)).unwrap();
            }
        }
    }));
    let peer = Client::with_options(options).unwrap();
    let peer_app = router_with_operations(Arc::new(store.with_isolated_client(&peer)), operations);
    let ctx = pause_context(&moving, lease.clone());
    let writer = store.clone();
    let settle = tokio::spawn(async move {
        tokio::time::timeout(Duration::from_secs(3), captured_rx)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            publish_pause(&writer, &ctx, &moving, &"a".repeat(64))
                .await
                .unwrap(),
            Confirmed::Applied(())
        );
        resume_tx.send(()).unwrap();
    });
    let fresh = send(&peer_app, "fresh").await;
    settle.await.unwrap();
    let reopened = retained::open(&client, &name).await;
    let app = router_with_operations(
        reopened.clone(),
        Arc::new(
            crate::store::MongoOperationStore::open_for_test(&client, &name)
                .await
                .unwrap(),
        ),
    );
    // Each key replays its own stored HTTP response after terminal publication.
    assert_eq!(send(&app, "first").await, first);
    assert_eq!(send(&app, "fresh").await, fresh);
    assert_eq!(
        service.admit(&owner, "fixture", submission).await.unwrap(),
        applied
    );
    worker.run_one(id).await.unwrap();
    let settled = keyed_call(
        &app,
        &path,
        Method::GET,
        parent.owner.as_str(),
        "read",
        StatusCode::OK,
    )
    .await;
    assert_eq!(settled["status"], "paused");
    assert_eq!(settled["revision"], parent.revision + 2);
    assert_eq!(
        reopened
            .sandbox_controls
            .count_documents(doc! {})
            .await
            .unwrap(),
        1
    );
    let events = reopened.sandbox_events(&parent.id, 0, 100).await.unwrap();
    let transitions: Vec<_> = events
        .iter()
        .filter_map(|event| match event.kind {
            layer2_core::sandbox::SandboxEventKind::StatusChanged { from, to } => Some((from, to)),
            _ => None,
        })
        .collect();
    assert_eq!(
        transitions,
        [
            (SandboxStatus::Active, SandboxStatus::Pausing),
            (SandboxStatus::Pausing, SandboxStatus::Paused)
        ]
    );
    client.database(&name).drop().await.unwrap();
    assert_eq!(fresh["status"], "pausing");
    assert_eq!(fresh["revision"], parent.revision + 1);
    for field in ["operation_id", "started_at", "result_due_at"] {
        assert_eq!(
            fresh["lifecycle"]["result"][field], expected[field],
            "fresh Pause 202 {field} after settlement"
        );
    }
}
