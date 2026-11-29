use std::sync::{Arc, Mutex};

use layer2_core::{ActivityQuery, ActivityStore, StoreError, SubjectId};
use mongodb::{
    bson::{doc, DateTime, Document},
    event::{command::CommandEvent, EventHandler},
};

use super::{
    activity_pages, activity_retention, auth_key, database, insert, MongoStores, ACTIVITY,
};
use crate::store::{
    auth::PROXY_GRANTS,
    mongo::STARTUP_COMMANDS,
    sandbox_mongo::{AGENT_LOG, SANDBOX_EVENTS},
    sandbox_usage::EVENTS as SANDBOX_USAGE_EVENTS,
    schema::refuse_unknown_versions,
};

const STREAMS: [&str; 5] = [
    ACTIVITY,
    AGENT_LOG,
    SANDBOX_USAGE_EVENTS,
    PROXY_GRANTS,
    SANDBOX_EVENTS,
];
const FUTURE_VERSION: i64 = 99;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn startup_leaves_stream_documents_to_readers_and_explicit_audit() {
    let (client, name) = database().await;
    let db = client.database(&name);
    let retention = activity_retention::RETENTION;
    activity_retention::prepare_activity_schema(&db, retention).await;
    let now = DateTime::now();
    let older = DateTime::from_millis(now.timestamp_millis() - 1000);
    db.collection::<Document>(ACTIVITY)
        .insert_many((0..1024).map(|index| activity_pages::document(index, older)))
        .await
        .unwrap();
    let actor = SubjectId::new("schema-startup-single-reader");
    let mut current = activity_pages::row(1024);
    current.actor = Some(actor.clone());
    let mut current_doc = activity_pages::document(1024, now);
    current_doc.insert(
        "record",
        mongodb::bson::serialize_to_bson(&current).unwrap(),
    );
    insert(&client, &name, ACTIVITY, current_doc).await;
    let mut future = activity_pages::document(1025, now);
    future.insert("document_schema_version", FUTURE_VERSION);
    insert(&client, &name, ACTIVITY, future).await;
    for collection in [
        AGENT_LOG,
        SANDBOX_USAGE_EVENTS,
        PROXY_GRANTS,
        SANDBOX_EVENTS,
    ] {
        db.collection::<Document>(collection)
            .insert_many((0..1024_i64).map(|index| {
                doc! {"_id": index, "document_schema_version": 1_i64,
                "agent_id": "schema-fixture", "sandbox_id": "schema-fixture", "seq": index}
            }))
            .await
            .unwrap();
        insert(
            &client,
            &name,
            collection,
            doc! {"_id": "future-row", "document_schema_version": FUTURE_VERSION},
        )
        .await;
    }

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let commands = Arc::new(Mutex::new(Vec::new()));
    let recorded = commands.clone();
    let handler = EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            let collection = event
                .command
                .get_str(&event.command_name)
                .ok()
                .map(str::to_owned);
            recorded
                .lock()
                .unwrap()
                .push((event.command_name, collection));
        }
    });
    let stores = STARTUP_COMMANDS
        .scope(
            handler,
            MongoStores::connect(
                &uri,
                &name,
                "schema-fixture",
                &auth_key(),
                retention,
                ("runtime-schema-fixture", None),
            ),
        )
        .await;
    {
        let commands = commands.lock().unwrap();
        assert!(commands
            .iter()
            .any(|(command, _)| command == "listCollections"));
        for (command, collection) in commands.iter() {
            if let Some(collection) = collection.as_deref().filter(|name| STREAMS.contains(name)) {
                assert!(
                    !matches!(
                        command.as_str(),
                        "find" | "aggregate" | "count" | "distinct"
                    ),
                    "startup sent {command} to {collection}"
                );
            }
        }
    }
    let stores = stores.expect("unsupported stream rows should not prevent Mongo startup");

    let page = stores
        .activity
        .list(&ActivityQuery {
            actor: Some(actor),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].id, current.id);
    assert!(matches!(
        stores.activity.list(&ActivityQuery::default()).await,
        Err(StoreError::Malformed(message)) if message == format!("unsupported document schema version {FUTURE_VERSION}")
    ));

    for collection in STREAMS {
        assert!(matches!(
            refuse_unknown_versions(&db, &[collection]).await,
            Err(StoreError::Malformed(message)) if message.contains(collection)
        ));
    }
    db.drop().await.unwrap();
}
