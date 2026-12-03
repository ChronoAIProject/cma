//! An authorization read retries a transient failure of its transaction's
//! opening snapshot barrier within the read's attempt budget, as it retries a
//! transient read; any other start failure stays final (503
//! `resource_access_unavailable` at the public interface).
use super::*;
use crate::store::sandbox_mongo::TRANSACTION_ATTEMPTS;

#[derive(Default)]
struct Started(Mutex<Vec<Document>>);

impl Started {
    fn take(&self) -> Vec<Document> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// A reader bound to the application database exactly as production binds it
/// (`store/mongo/options.rs`), so every authorization transaction opens with
/// the collectionless barrier `aggregate: 1` (`transaction_barrier.rs`).
async fn production_reader(name: &str, app: &str, started: &Arc<Started>) -> Client {
    let mut options = ClientOptions::parse(std::env::var("CHRONO_TEST_MONGODB_URI").unwrap())
        .await
        .unwrap();
    crate::store::transaction_barrier::bind(&mut options, name);
    options.app_name = Some(app.to_owned());
    let started = started.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            started.0.lock().unwrap().push(event.command);
        }
    }));
    Client::with_options(options).unwrap()
}

fn barriers(commands: &[Document]) -> usize {
    let barrier = |command: &&Document| matches!(command.get("aggregate"), Some(Bson::Int32(1)));
    commands.iter().filter(barrier).count()
}

fn lineage_reads(commands: &[Document]) -> usize {
    commands
        .iter()
        .filter(|command| command.get_str("aggregate").is_ok())
        .count()
}

/// Fail this reader's next `times` aggregates with `code` and `labels`.
async fn fail_aggregates(admin: &Client, app: &str, times: usize, code: i32, labels: &[&str]) {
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

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a failpoint-enabled replica set"]
async fn transient_snapshot_barrier_failures_retry_within_the_read_budget() {
    let (admin, name) = database("access_snapshot_barrier").await;
    let app = format!("access-barrier-{}", uuid::Uuid::new_v4());
    let started = Arc::new(Started::default());
    let client = production_reader(&name, &app, &started).await;
    let (store, target) = fixture(&client, &name).await;
    let expected = store.resource_access_snapshot(&target).await.unwrap();
    let opening = unfailed_transactional_read(&store, &target, &started).await;
    assert_eq!(
        (barriers(&opening), lineage_reads(&opening)),
        (1, 1),
        "the production-bound reader opens each transaction with the barrier"
    );
    const TRANSIENT: &[&str] = &["TransientTransactionError"];
    // (failures, code, labels, recovers): WriteConflict, SnapshotUnavailable and
    // NoSuchTransaction with the transient label; the whole budget; a
    // non-transient error; and an uncertain earlier transaction.
    let cases: [(usize, i32, &[&str], bool); 7] = [
        (1, 112, TRANSIENT, true),
        (1, 246, TRANSIENT, true),
        (1, 251, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS - 1, 246, TRANSIENT, true),
        (TRANSACTION_ATTEMPTS, 246, TRANSIENT, false),
        (1, 2, &[], false),
        (
            1,
            50,
            &[
                "TransientTransactionError",
                "UnknownTransactionCommitResult",
            ],
            false,
        ),
    ];
    for (failures, code, labels, recovers) in cases {
        let case = format!("{failures} x code {code} {labels:?}");
        for snapshot_session in [false, true] {
            let reader = store.clone().with_access_snapshot_session(snapshot_session);
            started.take();
            fail_aggregates(&admin, &app, failures, code, labels).await;
            let result = reader.resource_access_snapshot(&target).await;
            clear_failpoint(&admin).await;
            let commands = started.take();
            // A transient failure is retried on a fresh session up to the budget;
            // any other failure is final after one attempt.
            let attempts = if labels == TRANSIENT {
                failures + usize::from(recovers)
            } else {
                1
            };
            if snapshot_session {
                // No transaction, so no barrier: the read's own policy applies.
                assert_eq!(barriers(&commands), 0, "{case}");
                assert_eq!(lineage_reads(&commands), attempts, "{case}");
            } else {
                assert_eq!(barriers(&commands), attempts, "{case}");
                assert_eq!(lineage_reads(&commands), usize::from(recovers), "{case}");
            }
            if recovers {
                assert_eq!(
                    result.as_ref(),
                    Ok(&expected),
                    "{case}, session {snapshot_session}"
                );
            } else {
                assert_eq!(
                    result,
                    Err(ResourceAccessStoreError::Unavailable),
                    "{case}, session {snapshot_session}"
                );
            }
            // Nothing is left behind: the next read is the same coherent snapshot.
            assert_eq!(
                reader.resource_access_snapshot(&target).await.as_ref(),
                Ok(&expected)
            );
        }
    }
    admin.database(&name).drop().await.unwrap();
    client.shutdown().await;
    admin.shutdown().await;
}

/// The commands one unfailed transactional read sends.
async fn unfailed_transactional_read(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    started: &Started,
) -> Vec<Document> {
    started.take();
    store
        .clone()
        .with_access_snapshot_session(false)
        .resource_access_snapshot(target)
        .await
        .unwrap();
    started.take()
}
