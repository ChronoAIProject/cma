//! CMA sender phases for the isolated cross-repository usage drill.

use super::{mongo_tests::shadow_cases, *};
use crate::{
    config::UsageExportConfig,
    sandbox_usage_export::{Receipt, UsageExporter},
};
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const LOOPBACK: &str = "127.0.0.1";
const MAX_EVENTS: usize = 32;

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Event {
    id: String,
    stream: String,
    owner: String,
    sequence: u64,
    digest: String,
    canonical: String,
}

#[derive(Deserialize, Serialize)]
struct Manifest {
    database: String,
    owners: [String; 5],
    events: Vec<Event>,
}

fn artifact(name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("CMA_SHADOW_DRILL_DIR").unwrap()).join(name)
}

fn write(name: &str, result: &impl Serialize) {
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(artifact(name))
        .unwrap();
    file.write_all(&serde_json::to_vec(result).unwrap())
        .unwrap();
}

fn loopback(value: &str, scheme: &str) -> reqwest::Url {
    let url = reqwest::Url::parse(value).expect("valid drill URL");
    assert_eq!(url.scheme(), scheme);
    assert_eq!(url.host_str(), Some(LOOPBACK));
    assert!(url.port().is_some());
    assert!(url.username().is_empty() && url.password().is_none() && url.fragment().is_none());
    url
}

async fn rows(database: &Database) -> Vec<Document> {
    let rows: Vec<_> = crate::store::durability::majority_collection::<Document>(database, OUTBOX)
        .find(doc! {})
        .sort(doc! {"stream_id": 1, "sequence": 1})
        .limit((MAX_EVENTS + 1) as i64)
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!((1..=MAX_EVENTS).contains(&rows.len()));
    rows
}

fn events(rows: &[Document]) -> Vec<Event> {
    rows.iter()
        .map(|row| {
            let event = FrozenUsageEvent::read(row).unwrap();
            Event {
                id: event.event_id,
                stream: event.stream_id,
                owner: row.get_str("owner").unwrap().into(),
                sequence: event.sequence,
                digest: event.digest,
                canonical: String::from_utf8(event.payload).unwrap(),
            }
        })
        .collect()
}

fn receipt(row: &Document) -> Option<Receipt> {
    let delivery = row.get_document("delivery").ok()?;
    if delivery.get_str("status").unwrap() != "accepted" {
        return None;
    }
    let receipt: Receipt =
        mongodb::bson::deserialize_from_bson(delivery.get("receipt").unwrap().clone()).unwrap();
    receipt
        .validate(&FrozenUsageEvent::read(row).unwrap())
        .unwrap();
    Some(receipt)
}

#[tokio::test]
#[ignore = "requires the isolated cross-repository shadow drill runner"]
async fn real_receiver_child() {
    let phase = std::env::var("CMA_SHADOW_DRILL_PHASE").unwrap();
    let uri = std::env::var("CMA_SHADOW_DRILL_MONGO").unwrap();
    let mongo = loopback(&uri, "mongodb");
    assert_eq!(mongo.path(), "/");
    assert_eq!(
        mongo.query(),
        Some("directConnection=true&replicaSet=cma_shadow_drill")
    );
    if phase == "seed" {
        let database = shadow_cases::seed(&uri).await;
        write(
            "manifest.json",
            &Manifest {
                database: database.name().into(),
                owners: shadow_cases::OWNERS.map(ToOwned::to_owned),
                events: events(&rows(&database).await),
            },
        );
        return;
    }

    let manifest: Manifest =
        serde_json::from_slice(&std::fs::read(artifact("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.owners, shadow_cases::OWNERS);
    let suffix = manifest
        .database
        .strip_prefix("cma_usage_capture_")
        .unwrap();
    assert!(suffix.len() == 32 && uuid::Uuid::parse_str(suffix).is_ok());
    let client = Client::with_uri_str(&uri).await.unwrap();
    let database = client.database(&manifest.database);
    let before = rows(&database).await;
    assert_eq!(events(&before), manifest.events);
    let first = &before[0];
    if matches!(phase.as_str(), "observe" | "recover") {
        let pending = first.get_document("delivery").unwrap();
        assert_eq!(pending.get_str("status").unwrap(), "pending");
        assert_eq!(pending.get_i64("generation").unwrap(), 1);
        assert_eq!(pending.get("receipt"), Some(&mongodb::bson::Bson::Null));
        assert_eq!(pending.get("reason"), Some(&mongodb::bson::Bson::Null));
        assert!(
            pending
                .get_datetime("lease_until")
                .unwrap()
                .timestamp_millis()
                > mongodb::bson::DateTime::now().timestamp_millis()
        );
        assert!(before[1..].iter().all(|row| !row.contains_key("delivery")));
        if phase == "observe" {
            write(
                "pending.json",
                &serde_json::json!({"event_id": manifest.events[0].id, "generation": 1}),
            );
            return;
        }
        let result = database
            .collection::<Document>(OUTBOX)
            .update_one(
                doc! {"_id": &manifest.events[0].id, "delivery.generation": 1_i64},
                doc! {"$set": {"delivery.lease_until": mongodb::bson::DateTime::from_millis(0),
                "delivery.due_at": mongodb::bson::DateTime::from_millis(0)}},
            )
            .await
            .unwrap();
        assert_eq!(result.modified_count, 1);
    }
    let base_url = loopback(&std::env::var("CMA_SHADOW_DRILL_RECEIVER").unwrap(), "http");
    assert!(base_url.query().is_none());
    let capture = shadow_cases::capture_config();
    let namespace = capture.namespace.clone();
    let store = CaptureStore::open(&client, &manifest.database, capture)
        .await
        .unwrap();
    let exporter = UsageExporter::new(
        store,
        &UsageExportConfig {
            base_url,
            namespace,
            credential_ref: "CMA_SHADOW_DRILL_BEARER".into(),
            client_credentials: None,
        },
    )
    .unwrap();

    assert!(matches!(
        phase.as_str(),
        "interrupt" | "recover" | "deliver"
    ));
    if phase != "deliver" {
        exporter.sweep(&mut String::new()).await.unwrap();
        assert_eq!(
            phase, "recover",
            "receiver must hold the response until the sender is killed"
        );
        let rows = rows(&database).await;
        assert_eq!(events(&rows), manifest.events);
        assert_eq!(
            rows[0]
                .get_document("delivery")
                .unwrap()
                .get_i64("generation")
                .unwrap(),
            2
        );
        write("recovered.json", &receipt(&rows[0]).unwrap());
        return;
    }
    for _ in 0..MAX_EVENTS {
        exporter.sweep(&mut String::new()).await.unwrap();
        let rows = rows(&database).await;
        assert_eq!(events(&rows), manifest.events);
        if let Some(receipts) = rows.iter().map(receipt).collect::<Option<Vec<_>>>() {
            write("receipts.json", &receipts);
            return;
        }
    }
    panic!("all shadow usage events must have matching durable receipts");
}
