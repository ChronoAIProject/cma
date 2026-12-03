//! Input admission authorizes before it consults idempotency. A transient
//! failure of the authorization snapshot's opening barrier is retried, so a
//! changed body still gets the typed 422 replay refusal and the same body
//! replays the original receipt; a permanent or exhausted failure is the typed
//! 503. None of them changes the durable command, order or operation records.
use super::rest_receipt_recovery_tests::{router, send, Commands};
use super::*;
use crate::store::sandbox_mongo::TRANSACTION_ATTEMPTS;
use axum::http::StatusCode;
use mongodb::error::ErrorKind;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

const TRANSIENT: &[&str] = &["TransientTransactionError"];
const UNCERTAIN: &[&str] = &[
    "TransientTransactionError",
    "UnknownTransactionCommitResult",
];

/// Barrier failures, their code and labels, the request body, and the typed
/// problem it must get (`None`: the original receipt replays).
type Case<'a> = (
    usize,
    i32,
    &'a [&'a str],
    &'a str,
    Option<(StatusCode, &'a str)>,
);

/// The barrier commands this client sent, and the codes of those that failed.
#[derive(Default)]
struct Barriers {
    sent: Mutex<HashSet<i32>>,
    failed: Mutex<Vec<i32>>,
}

/// A client bound to the application database as production binds it, so
/// every authorization transaction opens with the barrier `aggregate: 1`.
async fn production_client(name: &str, app: &str, barriers: &Arc<Barriers>) -> Client {
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    crate::store::transaction_barrier::bind(&mut options, name);
    options.app_name = Some(app.to_owned());
    let barriers = barriers.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| match event {
        CommandEvent::Started(event)
            if matches!(event.command.get("aggregate"), Some(Bson::Int32(1))) =>
        {
            barriers.sent.lock().unwrap().insert(event.request_id);
        }
        CommandEvent::Failed(event)
            if barriers.sent.lock().unwrap().contains(&event.request_id) =>
        {
            let code = match event.failure.kind.as_ref() {
                ErrorKind::Command(error) => error.code,
                _ => -1,
            };
            barriers.failed.lock().unwrap().push(code);
        }
        _ => {}
    }));
    Client::with_options(options).unwrap()
}

async fn fail_barriers(admin: &Client, app: &str, times: usize, code: i32, labels: &[&str]) {
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": i32::try_from(times).unwrap()},
            "data": {
                "failCommands": ["aggregate"], "appName": app,
                "errorCode": code, "errorLabels": labels,
            },
        })
        .await
        .unwrap();
}

async fn clear_failpoint(admin: &Client) {
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
}

/// Every durable record an Input admission writes.
async fn durable(store: &MongoSandboxStore, client: &Client, name: &str) -> [Vec<Document>; 3] {
    let all = |collection: mongodb::Collection<Document>| async move {
        let mut cursor = collection
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .await
            .unwrap();
        let mut rows = Vec::new();
        while cursor.advance().await.unwrap() {
            rows.push(cursor.deserialize_current().unwrap());
        }
        rows
    };
    [
        all(store.agent_commands.clone_with_type()).await,
        all(store.agent_command_orders.clone_with_type()).await,
        all(client
            .database(name)
            .collection(crate::store::operation::OPERATIONS))
        .await,
    ]
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn input_authorization_barrier_failures_keep_typed_replay_and_unavailable_outcomes() {
    let (admin, name) = database("rest_authorization_barrier").await;
    let app = format!("input-barrier-{}", uuid::Uuid::new_v4());
    let barriers = Arc::new(Barriers::default());
    let client = production_client(&name, &app, &barriers).await;
    let (store, agent, parent) = fixture(&name, &client).await;
    store
        .create_workspace(ready_workspace(
            &parent,
            agent.workspace_id.as_str(),
            "project",
        ))
        .await
        .unwrap();
    let (mut worktree, _) = worktree_and_agent(&parent.id);
    worktree.id = agent.worktree_id.clone();
    worktree.workspace_id = agent.workspace_id.clone();
    worktree.agent_id = Some(agent.id.clone());
    store.create_worktree(worktree).await.unwrap();
    let store = Arc::new(store);
    let commands = Arc::new(Commands {
        inner: store.clone(),
        unavailable: AtomicBool::new(false),
        reserves: AtomicU64::new(0),
    });
    let router = router(&client, &name, commands.clone()).await;
    let body = r#"{"text":"Inspect this."}"#;
    let accepted = send(&router, &agent, body).await;
    assert_eq!(accepted, (StatusCode::ACCEPTED, json!({"queued":true})));
    let recorded = durable(&store, &client, &name).await;
    assert!(recorded.iter().all(|rows| rows.len() == 1), "{recorded:?}");

    let replay_refused = (StatusCode::UNPROCESSABLE_ENTITY, "idempotency_key_reused");
    let unavailable = (
        StatusCode::SERVICE_UNAVAILABLE,
        "resource_access_unavailable",
    );
    let cases: [Case; 6] = [
        // Authorization recovers, then idempotency refuses the changed body.
        (
            1,
            246,
            TRANSIENT,
            r#"{"text":"Different command"}"#,
            Some(replay_refused),
        ),
        (
            TRANSACTION_ATTEMPTS - 1,
            112,
            TRANSIENT,
            r#"{"text":"Different command"}"#,
            Some(replay_refused),
        ),
        // Authorization recovers, then the same body replays the original receipt.
        (1, 251, TRANSIENT, body, None),
        // A permanent, exhausted or uncertain failure is the typed 503.
        (
            1,
            2,
            &[],
            r#"{"text":"Different command"}"#,
            Some(unavailable),
        ),
        (
            TRANSACTION_ATTEMPTS,
            246,
            TRANSIENT,
            body,
            Some(unavailable),
        ),
        (1, 50, UNCERTAIN, body, Some(unavailable)),
    ];
    for (failures, code, labels, request, expected) in cases {
        let case = format!("{failures} x code {code} {labels:?}");
        barriers.failed.lock().unwrap().clear();
        fail_barriers(&admin, &app, failures, code, labels).await;
        let (status, problem): (StatusCode, Value) = send(&router, &agent, request).await;
        clear_failpoint(&admin).await;
        match expected {
            Some((expected_status, expected_code)) => {
                assert_eq!(status, expected_status, "{case}: {problem}");
                assert_eq!(problem["code"], expected_code, "{case}");
            }
            None => assert_eq!((status, problem), accepted, "{case}"),
        }
        // Exactly the injected failures, all at the authorization barrier.
        assert_eq!(
            *barriers.failed.lock().unwrap(),
            vec![code; failures],
            "{case}"
        );
        assert_eq!(durable(&store, &client, &name).await, recorded, "{case}");
        assert_eq!(commands.reserves.load(Ordering::SeqCst), 1, "{case}");
    }
    admin.database(&name).drop().await.unwrap();
    client.shutdown().await;
    admin.shutdown().await;
}
