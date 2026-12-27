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
    "work_item_id":"wrk_1","agent_ids":["agt_1","agt_2"],
    "pending":true,"act_at":DateTime::from_millis(0),"attempts":0_i64,"claim":0_i64};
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

/// Rewrites a document the way time passing would.
async fn rewrite(database: &Database, id: &str, set: Document) {
    let rows = database.collection::<Document>(COLLECTION);
    let written = rows.update_one(doc! {"_id":id}, doc! {"$set":set}).await;
    assert_eq!(written.unwrap().matched_count, 1);
}

/// When a document goes, for an event that arrived `seconds` ago.
fn arrived(seconds: u64) -> DateTime {
    DateTime::from_millis(DateTime::now().timestamp_millis() + KEPT_MILLIS - millis(seconds))
}

/// How far from now the document is next due, in seconds.
fn due_in(row: &Document) -> i64 {
    let at = row.get_datetime("act_at").unwrap().timestamp_millis();
    (at - DateTime::now().timestamp_millis()) / 1000
}

fn about(seconds: i64, expected: u64) -> bool {
    let expected = i64::try_from(expected).unwrap();
    (expected - 20..=expected + 20).contains(&seconds)
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn an_event_is_acted_on_by_one_replica_at_a_time_until_it_is_done() {
    let database = migrated().await;
    let (one, other) = (
        MongoGuildWorkEventStore::handles(&database),
        MongoGuildWorkEventStore::handles(&database),
    );
    assert_eq!(one.claim().await, Ok(None));
    assert_eq!(one.record(&[offered("evt_1")]).await, Ok(1));

    // Two replicas reach for it at once: one has it, as it was recorded.
    let (first, second) = tokio::join!(one.claim(), other.claim());
    let mut claims: Vec<_> = [first.unwrap(), second.unwrap()]
        .into_iter()
        .flatten()
        .collect();
    assert_eq!(claims.len(), 1);
    let first = claims.remove(0);
    assert_eq!(first.event, offered("evt_1"));
    assert_eq!((first.attempts, first.claim), (0, 1));
    let stored = rows(&database).await.remove(0);
    assert!(about(due_in(&stored), EVENT_CLAIM_SECONDS));

    // Put off, it is due when it was put off to, and that is counted.
    let later = Duration::from_secs(300);
    assert_eq!(one.rest(&first, later).await, Ok(()));
    assert_eq!(other.claim().await, Ok(None));
    let stored = rows(&database).await.remove(0);
    assert!(about(due_in(&stored), 300));
    assert_eq!(stored.get_i64("attempts").ok(), Some(1));

    // The replica that had it is lost, and another takes it once the
    // claim has run out. Whatever the first still writes changes nothing.
    rewrite(&database, "evt_1", doc! {"act_at":DateTime::from_millis(0)}).await;
    let second = other.claim().await.unwrap().unwrap();
    assert_eq!((second.attempts, second.claim), (1, 2));
    let held = rows(&database).await.remove(0);
    assert_eq!(one.done(&first).await, Ok(()));
    assert_eq!(one.rest(&first, Duration::ZERO).await, Ok(()));
    assert_eq!(rows(&database).await.remove(0), held);

    // Acted on, it is done with. Its document stays, so that the same
    // event sent again is not taken for a new one.
    assert_eq!(other.done(&second).await, Ok(()));
    let stored = rows(&database).await.remove(0);
    assert!(!stored.contains_key("pending") && !stored.contains_key("act_at"));
    assert_eq!(stored.get_str("_id").ok(), Some("evt_1"));
    assert_eq!(one.record(&[offered("evt_1")]).await, Ok(0));
    assert_eq!(one.claim().await, Ok(None));
    assert_eq!(rows(&database).await.remove(0), stored);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable MongoDB replica set"]
async fn events_are_taken_up_oldest_first_and_what_cannot_be_acted_on_is_passed_over() {
    let database = migrated().await;
    let store = MongoGuildWorkEventStore::handles(&database);
    let ids = ["evt_old", "evt_new", "evt_odd", "evt_first", "evt_second"];
    let batch: Vec<_> = ids.iter().map(|id| offered(id)).collect();
    assert_eq!(store.record(&batch).await, Ok(5));
    // One arrived too long ago to be acted on: the look at what its
    // workspace has open makes up for it.
    let old = arrived(EVENT_ACTED_SECONDS + 60);
    rewrite(&database, "evt_old", doc! {"expire_at":old}).await;
    // One is of a kind this version does not know, and arrived first of
    // those still acted on.
    let odd = doc! {"kind":"something_new","expire_at":arrived(900)};
    rewrite(&database, "evt_odd", odd).await;
    for (id, ago) in [("evt_first", 600), ("evt_second", 300), ("evt_new", 5)] {
        rewrite(&database, id, doc! {"expire_at":arrived(ago)}).await;
    }
    // One was recorded by a version that acted on nothing.
    let rows_of = database.collection::<Document>(COLLECTION);
    let before = doc! {"_id":"evt_before","document_schema_version":1_i64,
    "kind":"connection_changed","guild_workspace_id":"wsp_1","expire_at":arrived(60)};
    rows_of.insert_one(before.clone()).await.unwrap();

    let mut taken = Vec::new();
    while let Some(held) = store.claim().await.unwrap() {
        taken.push(held.event.event_id.clone());
        assert_eq!(store.done(&held).await, Ok(()));
    }
    assert_eq!(taken, ["evt_first", "evt_second", "evt_new"]);

    let stored = rows(&database).await;
    let row = |id: &str| {
        let found = stored
            .iter()
            .find(|row| row.get_str("_id").ok() == Some(id));
        found.unwrap().clone()
    };
    // Still marked as not acted on, and never reached for.
    let old = row("evt_old");
    assert_eq!(old.get_bool("pending").ok(), Some(true));
    assert_eq!(old.get_i64("claim").ok(), Some(0));
    // Put out of the way for a while, so that the ones after it are
    // reached.
    let odd = row("evt_odd");
    assert_eq!(odd.get_bool("pending").ok(), Some(true));
    assert!(about(due_in(&odd), UNREADABLE_SECONDS));
    assert_eq!(row("evt_before"), before);
    database.drop().await.unwrap();
}
