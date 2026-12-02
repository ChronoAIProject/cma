//! Exercise the guarded Ready write that precedes retained connection recovery.
use super::*;
use mongodb::event::{command::CommandEvent, EventHandler};
use mongodb::options::ClientOptions;
use std::sync::Mutex;

async fn disable(admin: &mongodb::Client) {
    admin
        .database("admin")
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
}

async fn failpoint_client() -> (mongodb::Client, ClientOptions, String) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("disposable replica set");
    let admin = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let app = format!("cma-prepared-publication-{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.app_name = Some(app.clone());
    (admin, options, app)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at disposable replica set"]
async fn prepared_connection_contention_releases_only_new_lease_and_preserves_input() {
    for failures in [1_i32, 40] {
        let (admin, options, app) = failpoint_client().await;
        let client = mongodb::Client::with_options(options).unwrap();
        let fixture = Arc::new(ScopedStartupFixture::new(client).await);
        let agent = fixture
            .admit("prepared-known-abort", Some("preserve this exact input"))
            .await;
        let original = fixture.command(&agent).await.unwrap();
        let opening = HeldOpen::begin(&fixture, &agent).await;
        let target = opening.target(&agent.id);
        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": { "times": failures },
                "data": { "failCommands": ["update"], "appName": app,
                    "errorCode": 112_i32, "errorLabels": ["TransientTransactionError"] },
            })
            .await
            .unwrap();
        let _outcome = opening.finish().await;
        disable(&admin).await;
        let stored = fixture.stored(&agent.id).await;
        let command = fixture.command(&agent).await.unwrap();
        assert_eq!(command.get("_id"), original.get("_id"));
        assert_eq!(fixture.open_calls(), 1);
        if stored.status == AgentStatus::Ready {
            assert_eq!(command.get_str("status").unwrap(), "queued");
            assert_eq!(
                stored.conversation.conversation_id.as_deref(),
                Some(target.conversation_id.as_str())
            );
        } else {
            assert_eq!(stored.status, AgentStatus::Starting);
            assert_eq!(command, original);
            assert!(!fixture.is_attached(&target));
            assert!(startup_row(&fixture, &agent.id)
                .await
                .get("startup_ready_receipt")
                .is_none());
        }
        fixture.database.clone().drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at disposable replica set"]
async fn prepared_connection_unknown_commit_never_releases_as_aborted_contention() {
    let (admin, mut options, app) = failpoint_client().await;
    let commits = Arc::new(Mutex::new(Vec::new()));
    let recorded = commits.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command_name == "commitTransaction" {
                recorded.lock().unwrap().push((
                    event.command.get_document("lsid").unwrap().clone(),
                    event.command.get_i64("txnNumber").unwrap(),
                ));
            }
        }
    }));
    let fixture =
        Arc::new(ScopedStartupFixture::new(mongodb::Client::with_options(options).unwrap()).await);
    let agent = fixture
        .admit("prepared-unknown-ready", Some("preserve original input"))
        .await;
    let original = fixture.command(&agent).await.unwrap();
    let opening = HeldOpen::begin(&fixture, &agent).await;
    let target = opening.target(&agent.id);
    commits.lock().unwrap().clear();
    admin
        .database("admin")
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": { "times": 10_i32 },
            "data": { "failCommands": ["commitTransaction"], "appName": app,
                "errorCode": 50_i32, "errorLabels": ["UnknownTransactionCommitResult"] },
        })
        .await
        .unwrap();
    let _outcome = opening.finish().await;
    disable(&admin).await;
    {
        let observed = commits.lock().unwrap();
        let first = observed.first().expect("the fault reached terminal commit");
        assert!(observed.iter().all(|commit| commit == first));
    }
    let current = fixture.stored(&agent.id).await;
    if current.status == AgentStatus::Starting {
        assert_eq!(fixture.command(&agent).await.unwrap(), original);
        assert!(!fixture.is_attached(&target));
    } else {
        assert_eq!(current.status, AgentStatus::Ready);
        let command = fixture.command(&agent).await.unwrap();
        assert_eq!(command.get("_id"), original.get("_id"));
        assert_eq!(command.get_str("status").unwrap(), "queued");
        assert_eq!(
            current.conversation.conversation_id.as_deref(),
            Some(target.conversation_id.as_str())
        );
    }
    assert_eq!(fixture.open_calls(), 1);
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_stale_publication_cannot_release_successor_claim() {
    let fixture = scoped_startup().await;
    let agent = fixture
        .admit("prepared-stale-ready", Some("stay pending"))
        .await;
    let command = fixture.command(&agent).await.unwrap();
    let opening = HeldOpen::begin(&fixture, &agent).await;
    let target = opening.target(&agent.id);
    let initial = fixture.admitted_lease(&agent.id).await;
    let collection = fixture.database.collection::<Document>("agents");
    let filter = doc! { "_id": agent.id.as_str(), "op_lease.op_id": &initial.op_id };
    assert_eq!(
        collection
            .update_one(filter, doc! { "$inc": { "op_lease.op_fence": 1_i64 } })
            .await
            .unwrap()
            .modified_count,
        1
    );
    let successor = fixture.admitted_lease(&agent.id).await;
    assert!(successor.op_fence > initial.op_fence);
    assert!(!matches!(
        opening.finish().await,
        Ok(Some(ScheduleOutcome::Completed))
    ));
    assert_eq!(fixture.admitted_lease(&agent.id).await, successor);
    assert_eq!(fixture.command(&agent).await.unwrap(), command);
    assert!(!fixture.is_attached(&target));
    fixture.database.clone().drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at disposable replica set"]
async fn prepared_connection_retry_guard_refuses_settings_or_input_mutation() {
    for case in 0..5 {
        let fixture = scoped_startup().await;
        let admitted = fixture
            .admit(
                "prepared-ready-snapshot-guard",
                Some("preserve original input"),
            )
            .await;
        let command = fixture.command(&admitted).await.unwrap();
        let opening = HeldOpen::begin(&fixture, &admitted).await;
        let target = opening.target(&admitted.id);
        // NonLifecycle admission keeps the first input on the command row. The
        // Agent document retains the numbered input witness the guard checks.
        let change = match case {
            1 => {
                let row = startup_row(&fixture, &admitted.id).await;
                let admitted_sha256 = row
                    .get_document("startup_first_input")
                    .unwrap()
                    .get_str("command_sha256")
                    .unwrap();
                let forged = if admitted_sha256 == "f".repeat(64) {
                    "e".repeat(64)
                } else {
                    "f".repeat(64)
                };
                doc! { "$set": { "startup_first_input.command_sha256": forged } }
            }
            2 => {
                let row = startup_row(&fixture, &admitted.id).await;
                let fence = row
                    .get_document("startup_command_origin")
                    .unwrap()
                    .get_i64("originating_fence")
                    .unwrap();
                doc! { "$set": { "startup_command_origin.originating_fence": fence + 1 } }
            }
            _ => {
                let mut edited = fixture.stored(&admitted.id).await;
                edited.revision += 1;
                match case {
                    0 => edited.conversation.settings = Some(edited.settings()),
                    3 => edited.conversation.runtime_generation = Some(2),
                    _ => edited.profile.content.system_prompt = "different startup profile".into(),
                }
                doc! { "$set": {
                    "record": mongodb::bson::serialize_to_document(&edited).unwrap(),
                    "revision": i64::try_from(edited.revision).unwrap(),
                }}
            }
        };
        let collection = fixture.database.collection::<Document>("agents");
        assert_eq!(
            collection
                .update_one(doc! { "_id": admitted.id.as_str() }, change)
                .await
                .unwrap()
                .modified_count,
            1,
            "case {case}"
        );
        assert!(
            !matches!(opening.finish().await, Ok(Some(ScheduleOutcome::Completed))),
            "case {case}"
        );
        assert_eq!(fixture.command(&admitted).await.unwrap(), command);
        assert!(startup_row(&fixture, &admitted.id)
            .await
            .get("startup_ready_receipt")
            .is_none());
        assert!(!fixture.is_attached(&target));
        fixture.database.clone().drop().await.unwrap();
    }
}
