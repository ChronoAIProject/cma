use super::profile::{self, AuthorityLog};
use layer2_core::SHARD_BUCKET_COUNT;
use mongodb::{
    bson::{doc, Bson, Document},
    options::ClientOptions,
    Client, Database,
};

pub(super) async fn check() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    assert!(options.repl_set_name.is_some());
    assert!(options.hosts.iter().all(|host| matches!(
        host,
        mongodb::options::ServerAddress::Tcp { host, .. } if host == "127.0.0.1" || host == "localhost" || host == "::1"
    )));
    let client = Client::with_options(options.clone()).unwrap();
    let db = client.database(&format!(
        "e1_authority_overlap_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let admin = client.database("admin");
    let rows = db.collection::<Document>("sandboxes");
    rows.insert_many((0..33).map(|i| doc! {"_id": format!("sandbox-{i:02}"), "shard_id": i}))
        .await
        .unwrap();
    let mut log = AuthorityLog::enable(&db).await;
    options.app_name = Some(profile::APP.to_owned());
    let serving = Client::with_options(options.clone())
        .unwrap()
        .database(db.name());
    let started = admin
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 1},
            "data": {
                "failCommands": ["find"], "appName": profile::APP,
                "namespace": format!("{}.sandboxes", db.name()),
                "blockConnection": true, "blockTimeMS": 1_500,
            },
        })
        .await
        .unwrap();
    let entered = match started.get("count").unwrap() {
        Bson::Int32(count) => i64::from(*count),
        Bson::Int64(count) => *count,
        count => panic!("unexpected failpoint count {count:?}"),
    };
    let read = tokio::spawn(async move { read_page(&serving).await });
    admin
        .run_command(doc! {
            "waitForFailPoint": "failCommand", "timesEntered": entered + 1, "maxTimeMS": 5_000,
        })
        .await
        .unwrap();
    assert!(!read.is_finished());
    profile::mark_inventory(&db, false).await.unwrap();
    profile::mark_inventory(&db, true).await.unwrap();
    assert!(!read.is_finished());
    assert_eq!(read.await.unwrap(), 33);
    assert_eq!(
        log.saw_released_page().await,
        Err("Mongo received a serving page before inventory release")
    );
    log.restore().await;
    println!("readyz_authority_overlap_rejected");

    let mut log = AuthorityLog::enable(&db).await;
    let serving = Client::with_options(options).unwrap().database(db.name());
    profile::mark_inventory(&db, false).await.unwrap();
    profile::mark_inventory(&db, true).await.unwrap();
    assert_eq!(read_page(&serving).await, 33);
    assert_eq!(log.saw_released_page().await, Ok(true));
    log.restore().await;
    db.drop().await.unwrap();
}

async fn read_page(serving: &Database) -> usize {
    let buckets = (0..SHARD_BUCKET_COUNT).map(i32::from).collect::<Vec<_>>();
    let mut cursor = serving
        .collection::<Document>("sandboxes")
        .find(doc! {
            "shard_id": {"$in": buckets},
            "retained_sandbox_quarantine": {"$exists": false},
        })
        .sort(doc! {"_id": 1})
        .limit(33)
        .await
        .unwrap();
    let mut returned = 0;
    while cursor.advance().await.unwrap() {
        returned += 1;
    }
    returned
}
