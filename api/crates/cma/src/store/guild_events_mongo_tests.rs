//! Runs against a disposable replica set: an event's own id is what makes
//! an event delivered twice, or to two replicas at once, one event.
use super::*;
use crate::store::migrations::guild_events as schema;

async fn database() -> Database {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable Mongo URI required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    client.database(&format!(
        "cma_guild_events_{}",
        uuid::Uuid::new_v4().simple()
    ))
}

async fn migrated() -> Database {
    let database = database().await;
    crate::store::prepare_guild_events_for_test(&database).await;
    database
}

fn offered(id: &str) -> GuildWorkEvent {
    GuildWorkEvent {
        event_id: id.into(),
        guild_workspace_id: "wsp_1".into(),
        sequence: Some(42),
        change: GuildWorkChange::WorkOffered {
            work_item_id: "wrk_1".into(),
            candidates: vec!["agt_1".into(), "agt_2".into()],
        },
    }
}

fn changed(id: &str, change: GuildWorkChange) -> GuildWorkEvent {
    GuildWorkEvent {
        change,
        ..offered(id)
    }
}

async fn rows(database: &Database) -> Vec<Document> {
    use futures_util::TryStreamExt;
    let rows = database.collection::<Document>(COLLECTION);
    let found = rows.find(doc! {}).sort(doc! {"_id":1}).await.unwrap();
    found.try_collect().await.unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn serving_waits_for_the_schema_step_and_refuses_drift() {
    let database = database().await;
    const UNMIGRATED: Result<(), &str> = Err("guild event schema must be migrated");
    assert_eq!(ready(&database).await, UNMIGRATED);
    let pending = schema::inspect(&database).await.unwrap();
    assert_eq!(pending.len(), 1);
    assert!(database.list_collection_names().await.unwrap().is_empty());
    let (collection, index) = pending.into_iter().next().unwrap();
    assert_eq!(collection, COLLECTION);
    assert!(schema::create(&database, index.clone()).await.unwrap());
    assert!(!schema::create(&database, index).await.unwrap());
    assert!(schema::inspect(&database).await.unwrap().is_empty());
    // The disposable replica set authenticates no user, so the schema check
    // passes and the privilege check is the one that still refuses. A
    // credential that holds the privileges is served in the authority test.
    const UNPRIVILEGED: Result<(), &str> = Err("guild event authority is incomplete");
    assert_eq!(ready(&database).await, UNPRIVILEGED);

    // An index nobody declared is drift, and serving stops for it.
    database
        .run_command(doc! {"createIndexes": COLLECTION,
        "indexes": [{"name": "unexpected", "key": {"kind": 1}}]})
        .await
        .unwrap();
    assert_eq!(ready(&database).await, Err("guild event index drift"));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn an_event_is_one_document_however_often_it_arrives() {
    let database = migrated().await;
    let store = MongoGuildWorkEventStore::handles(&database);
    let before = DateTime::now().timestamp_millis();
    let ended = changed(
        "evt_2",
        GuildWorkChange::RunEnded {
            work_item_id: "wrk_1".into(),
            run_id: "run_1".into(),
            state: "expired".into(),
        },
    );
    let stop = GuildWorkChange::WorkspaceStopChanged { stopped: true };
    let first = [offered("evt_1"), ended, changed("evt_3", stop)];
    assert_eq!(store.record(&first).await, Ok(3));
    let after = DateTime::now().timestamp_millis();
    let stored = rows(&database).await;
    assert_eq!(stored.len(), 3);

    let offer = &stored[0];
    let expire_at = offer.get_datetime("expire_at").unwrap().timestamp_millis();
    assert!((before + KEPT_MILLIS..=after + KEPT_MILLIS).contains(&expire_at));
    let mut expected = doc! {"_id":"evt_1","document_schema_version":1_i64,
    "kind":"work_offered","guild_workspace_id":"wsp_1","sequence":42_i64,
    "work_item_id":"wrk_1","agent_ids":["agt_1","agt_2"]};
    expected.insert("expire_at", DateTime::from_millis(expire_at));
    assert_eq!(offer, &expected);
    let kinds: Vec<&str> = stored
        .iter()
        .map(|row| row.get_str("kind").unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["work_offered", "run_ended", "workspace_stop_changed"]
    );
    assert_eq!(stored[1].get_str("run_state").unwrap(), "expired");
    assert!(stored[2].get_bool("stopped").unwrap());

    // The same batch again records nothing and changes nothing, not even
    // when the events go.
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert_eq!(store.record(&first).await, Ok(0));
    assert_eq!(rows(&database).await, stored);

    // What arrives beside an event recorded already is recorded. An id
    // named twice in one batch is one event, and a later event under an id
    // does not replace the first.
    let agent = GuildWorkChange::AgentChanged {
        agent_id: "agt_1".into(),
    };
    let mixed = [
        changed("evt_1", GuildWorkChange::ConnectionChanged),
        changed("evt_4", agent),
        offered("evt_5"),
        offered("evt_5"),
    ];
    assert_eq!(store.record(&mixed).await, Ok(2));
    let stored = rows(&database).await;
    let ids: Vec<&str> = stored
        .iter()
        .map(|row| row.get_str("_id").unwrap())
        .collect();
    assert_eq!(ids, ["evt_1", "evt_2", "evt_3", "evt_4", "evt_5"]);
    assert_eq!(stored[0], expected);
    assert_eq!(stored[3].get_array("agent_ids").unwrap().len(), 1);

    // Nothing of a batch is written when one of its events cannot be kept.
    let unkept = [offered("evt_6"), offered("evt 7")];
    assert_eq!(store.record(&unkept).await, Err(GuildWorkEventsUnavailable));
    assert_eq!(rows(&database).await.len(), 5);
    assert_eq!(store.record(&[]).await, Ok(0));
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn a_full_batch_delivered_to_two_replicas_at_once_is_recorded_once() {
    let database = migrated().await;
    let batch: Vec<GuildWorkEvent> = (0..100).map(|n| offered(&format!("evt_{n:03}"))).collect();
    let (one, other) = (
        MongoGuildWorkEventStore::handles(&database),
        MongoGuildWorkEventStore::handles(&database),
    );
    let (first, second) = tokio::join!(one.record(&batch), other.record(&batch));
    // Between them every event was recorded exactly once.
    assert_eq!(first.unwrap() + second.unwrap(), 100);
    assert_eq!(rows(&database).await.len(), 100);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set with test commands"]
async fn a_write_a_majority_did_not_acknowledge_is_not_a_stored_event() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").expect("failpoint URI required");
    let name = format!("guild-events-{}", uuid::Uuid::new_v4().simple());
    let mut options = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let client = mongodb::Client::with_options(options).unwrap();
    let database = client.database(&format!("cma_{}", name.replace('-', "_")));
    crate::store::prepare_guild_events_for_test(&database).await;
    let store = MongoGuildWorkEventStore::handles(&database);
    let admin = mongodb::Client::with_uri_str(&uri).await.unwrap();
    let arm = |data: Document| {
        let mut data = data;
        data.insert("failCommands", vec!["insert"]);
        data.insert("appName", name.clone());
        let admin = admin.database("admin");
        async move {
            admin
                .run_command(
                    doc! {"configureFailPoint":"failCommand","mode":{"times":1},"data":data},
                )
                .await
        }
    };
    let batch = [offered("evt_1"), offered("evt_2")];

    // The write is refused outright: nothing is stored, and Guild is asked
    // to send the batch again.
    arm(doc! {"errorCode": 121}).await.unwrap();
    assert_eq!(store.record(&batch).await, Err(GuildWorkEventsUnavailable));
    assert_eq!(rows(&database).await.len(), 0);

    // The write happens, and a majority does not acknowledge it in time.
    // That is not stored either, whatever became of the documents.
    let unacknowledged = doc! {"code":64_i32,"codeName":"WriteConcernFailed",
    "errmsg":"waiting for replication timed out"};
    arm(doc! {"writeConcernError": unacknowledged})
        .await
        .unwrap();
    assert_eq!(store.record(&batch).await, Err(GuildWorkEventsUnavailable));

    // Sent again, the batch is accepted once its events are durable, and
    // none of them is recorded a second time.
    assert_eq!(store.record(&batch).await, Ok(0));
    assert_eq!(rows(&database).await.len(), 2);
    admin
        .database("admin")
        .run_command(doc! {"configureFailPoint":"failCommand","mode":"off"})
        .await
        .unwrap();
    database.drop().await.unwrap();
}
