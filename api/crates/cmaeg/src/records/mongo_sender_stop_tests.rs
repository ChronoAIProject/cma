use super::*;
use crate::records::mongo::{self, MongoRecords};
use mongodb::{
    event::{command::CommandEvent, EventHandler},
    options::{ClientOptions, Credential, IndexOptions},
    Client,
};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[tokio::test]
#[ignore = "requires authenticated disposable service Mongo replica set"]
async fn sender_stop_reader_requires_versioned_catalog_and_exact_grants() {
    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let db = admin.database(&format!("sender_stop_{}", uuid::Uuid::new_v4().simple()));
    let result = exercise(&uri, &db).await;
    db.drop().await.unwrap();
    result.unwrap();
}

async fn exercise(uri: &str, db: &Database) -> Result<(), Box<dyn std::error::Error>> {
    let records = RecordClient::new("https://records.invalid", "fixture")?;
    let name = db.name();
    crate::migrations::legacy(db, "--migrate").await?;
    db.run_command(mongo::role(name, false)).await?;
    db.run_command(role(name, false)).await?;
    db.run_command(doc! {"createRole":"sender_without_catalog","roles":[],
    "privileges":[{"resource":{"db":name,"collection":COLLECTION},"actions":RUNTIME_ACTIONS}]})
        .await?;
    let password = uuid::Uuid::new_v4().to_string();
    let writes = Arc::new(AtomicUsize::new(0));
    let connect = |user: &'static str, grants: Vec<&'static str>| {
        let password = password.clone();
        let writes = Arc::clone(&writes);
        async move {
            db.run_command(doc! {"createUser":user,"pwd":&password,"roles":grants})
                .await?;
            let mut options = ClientOptions::parse(uri).await?;
            options.app_name = Some(format!("{name}-{user}"));
            options.retry_writes = Some(false);
            options.command_event_handler = Some(EventHandler::callback(move |event| {
                if matches!(event, CommandEvent::Started(ref started)
                    if matches!(started.command_name.as_str(), "insert" | "update" | "delete" | "findAndModify"))
                {
                    writes.fetch_add(1, Ordering::Relaxed);
                }
            }));
            options.credential = Some(
                Credential::builder()
                    .username(user.to_owned())
                    .password(password)
                    .source(name.to_owned())
                    .build(),
            );
            MongoRecords::open(Client::with_options(options)?.database(name))
                .await
                .map_err(Box::<dyn std::error::Error>::from)
        }
    };
    let legacy = connect("legacy", vec!["cma_eg_runtime"]).await?;
    let grants = vec!["cma_eg_runtime", "cma_eg_sender_stop_runtime"];
    let first = records
        .clone()
        .with_database(connect("first", grants.clone()).await?);
    let second = records
        .clone()
        .with_database(connect("second", grants).await?);
    let without_catalog = records.clone().with_database(
        connect(
            "restricted",
            vec!["cma_eg_runtime", "sender_without_catalog"],
        )
        .await?,
    );
    let old = records.with_database(legacy.clone());
    assert!(SenderStopRecords::open_if_installed(&old).await?.is_none());
    let keys = Arc::new(crate::ingress::routing_plan::fixture::keys());
    let mut coordinator = crate::tools::SenderStopCoordinator::open(
        first.clone(),
        keys.clone(),
        "https://issuer.example",
    )
    .await?;
    let recording = coordinator.recording();
    assert!(SenderStopRecords::open(&first).await.is_err());
    assert!(!db
        .list_collection_names()
        .await?
        .iter()
        .any(|name| name == COLLECTION));
    db.run_command(doc! {"collMod":MIGRATIONS,"validator":marker_validator()})
        .await?;
    crate::migrations::legacy(db, "--migrate").await?;
    assert!(has_validator(db, MIGRATIONS, &marker_validator()).await?);
    assert!(!marker_installed(db).await?);
    assert!(SenderStopRecords::open(&first).await.is_err());
    db.create_collection(COLLECTION)
        .validator(validator())
        .await?;
    db.collection::<Document>(MIGRATIONS)
        .insert_one(doc! {"_id":MARKER,"version":VERSION})
        .await?;
    crate::migrations::legacy(db, "--migrate").await?;
    assert!(SenderStopRecords::open(&old).await.is_err());
    assert!(SenderStopRecords::open(&without_catalog).await.is_err());
    assert!(SenderStopRecords::open_if_installed(&old).await.is_err());
    assert!(SenderStopRecords::open_if_installed(&without_catalog)
        .await
        .is_err());
    assert!(crate::tools::SenderStopCoordinator::open(
        without_catalog.clone(),
        keys.clone(),
        "https://issuer.example",
    )
    .await
    .is_err());
    legacy.put("channel", "owner", b"channel", None).await?;
    assert_eq!(legacy.get("channel").await?.blob, b"channel");
    let a = SenderStopRecords::open(&first).await?;
    let b = SenderStopRecords::open(&second).await?;
    let definition = serde_json::from_str(include_str!(
        "../../../cmaeg-core/tests/fixtures/channel.json"
    ))?;
    // The already-running coordinator activates storage after the marker appears.
    coordinator
        .close_channel(
            &definition,
            1,
            cma_resource_execution_protocol::Digest::new(&"c".repeat(64))?,
        )
        .await?;
    let receipt = recording.receipt.lock().unwrap().clone().unwrap();
    let key = receipt.request.original_key()?;
    let stored = b.load(key.as_str()).await?.unwrap();
    assert_eq!(stored.stage, SenderStopStage::ReceiptRecorded);
    let plaintext = cmaeg_core::seal::sender_stop::open(
        &keys,
        key.as_str(),
        stored.stage,
        stored.revision,
        &stored.sealed_evidence.bytes,
    )?;
    let evidence: serde_json::Value = serde_json::from_slice(&plaintext)?;
    assert_eq!(evidence["receipt"], serde_json::to_value(receipt)?);
    super::write_tests::exercise_writes(&a, &b, &writes).await;
    super::write_tests::recover_lost_write_acknowledgements(&a, &b, db).await;
    let id = "a".repeat(64);
    let raw = db.collection::<Document>(COLLECTION);
    let row = doc! {"_id":&id,"schema_version":VERSION,"revision":1_i64,
    "stage":"requested","sealed_evidence":Binary{ subtype:BinarySubtype::Generic, bytes:vec![1] }};
    assert!(a.load("").await.is_err());
    assert!(a.load(&"A".repeat(64)).await.is_err());
    let mut malformed = row.clone();
    malformed.insert("_id", "b".repeat(64));
    malformed.insert("revision", 1_i32);
    assert!(raw.insert_one(&malformed).await.is_err());
    raw.insert_one(&malformed)
        .bypass_document_validation(true)
        .await?;
    assert!(a.load(&"b".repeat(64)).await.is_err());
    raw.insert_one(row).await?;
    let (left, right) = tokio::try_join!(a.load(&id), b.load(&id))?;
    assert_eq!(left.unwrap().stage, SenderStopStage::Requested);
    assert_eq!(right.unwrap().stage, SenderStopStage::Requested);
    for drift in [
        doc! {"validator":{}},
        doc! {"validator":validator(),"validationAction":"warn"},
        doc! {"validator":validator(),"validationLevel":"moderate","validationAction":"error"},
    ] {
        let mut command = doc! {"collMod":COLLECTION};
        command.extend(drift);
        db.run_command(command).await?;
        assert!(SenderStopRecords::open(&first).await.is_err());
    }
    db.run_command(doc! {"collMod":COLLECTION,"validator":validator(),
    "validationAction":"error","validationLevel":"strict"})
        .await?;
    SenderStopRecords::open(&first).await?;
    raw.create_index(
        IndexModel::builder()
            .keys(doc! {"expires_at":1})
            .options(
                IndexOptions::builder()
                    .expire_after(std::time::Duration::ZERO)
                    .build(),
            )
            .build(),
    )
    .await?;
    assert!(SenderStopRecords::open(&first).await.is_err());
    Ok(())
}
