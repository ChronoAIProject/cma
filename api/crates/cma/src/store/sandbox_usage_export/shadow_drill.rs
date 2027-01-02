//! CMA sender phases for the isolated cross-repository usage drill.

use super::{mongo_tests::shadow_cases, *};
use crate::{
    config::UsageExportConfig,
    sandbox_usage_export::{Receipt, SweepCursor, UsageExporter},
};
use cma_usage::completeness_contract::{Basis, Statement};
use futures_util::TryStreamExt;
use mongodb::bson::DateTime;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::PathBuf};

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
    statements: Vec<FrozenStatement>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
struct FrozenStatement {
    id: String,
    digest: String,
    canonical: String,
}

async fn statements(database: &Database) -> Vec<(FrozenStatement, Option<CompletenessReceipt>)> {
    let rows: Vec<Document> = crate::store::durability::majority_collection(database, INVENTORY)
        .find(doc! {"_id.usage_completeness_outbox_v1": {"$exists": true}})
        .sort(doc! {"_id": 1})
        .limit((MAX_EVENTS + 1) as i64)
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert!((1..=MAX_EVENTS).contains(&rows.len()));
    rows.into_iter()
        .map(|row| {
            let payload = row.get_binary_generic("canonical").unwrap();
            let statement =
                Statement::from_value(serde_json::from_slice(payload).unwrap()).unwrap();
            let digest = records::hash(payload);
            assert_eq!(row.get_str("digest").unwrap(), digest);
            let receipt = (row.get_str("status").unwrap() == "accepted").then(|| {
                let receipt: CompletenessReceipt =
                    mongodb::bson::deserialize_from_bson(row.get("receipt").unwrap().clone())
                        .unwrap();
                assert_eq!(receipt.statement_id, statement.statement_id);
                assert_eq!(receipt.statement_digest, digest);
                assert_eq!(receipt.custody, "persisted");
                receipt
            });
            (
                FrozenStatement {
                    id: statement.statement_id,
                    digest,
                    canonical: String::from_utf8(payload.clone()).unwrap(),
                },
                receipt,
            )
        })
        .collect()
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
                statements: statements(&database)
                    .await
                    .into_iter()
                    .map(|(statement, receipt)| {
                        assert!(receipt.is_none());
                        statement
                    })
                    .collect(),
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
                &serde_json::json!({
                    "event_id": manifest.events[0].id, "digest": manifest.events[0].digest,
                    "generation": 1, "status": "pending", "receipt": null,
                }),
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
    let export_config = UsageExportConfig {
        base_url,
        namespace,
        credential_ref: "CMA_SHADOW_DRILL_BEARER".into(),
        client_credentials: None,
    };
    let exporter = UsageExporter::new(store.clone(), &export_config).unwrap();

    assert!(matches!(
        phase.as_str(),
        "interrupt" | "recover" | "initial" | "events" | "statement" | "deliver"
    ));
    if matches!(phase.as_str(), "interrupt" | "recover") {
        exporter.sweep(&mut Default::default()).await.unwrap();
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
    if phase == "statement" {
        drive_statement(&exporter, &database, &manifest).await;
        return;
    }
    let first_correction = manifest
        .events
        .iter()
        .find(|event| {
            let payload: serde_json::Value = serde_json::from_str(&event.canonical).unwrap();
            payload["kind"] == "correction"
        })
        .unwrap();
    if phase == "events" {
        let changed = database
            .collection::<Document>(OUTBOX)
            .update_one(
                doc! {"_id": &first_correction.id, "delivery.status": "pending"},
                doc! {"$set": {"delivery.due_at": DateTime::from_millis(0)}},
            )
            .await
            .unwrap();
        assert_eq!(changed.matched_count, 1);
    }
    if phase == "deliver" {
        due_statements(&database, DateTime::from_millis(0)).await;
    }
    let expected_allocated = allocated_minutes(&manifest);
    let mut cursor = SweepCursor::default();
    for _ in 0..(MAX_EVENTS * 4) {
        if phase == "initial" {
            exporter.sweep_one(&mut Default::default()).await.unwrap();
        } else if phase == "events" {
            exporter.sweep(&mut Default::default()).await.unwrap();
        } else {
            exporter.tick(&mut cursor).await.unwrap();
        }
        let rows = rows(&database).await;
        assert_eq!(events(&rows), manifest.events);
        let receipts = rows.iter().map(receipt).collect::<Option<Vec<_>>>();
        if phase == "initial" {
            let corrected = rows
                .iter()
                .position(|row| row.get_str("_id").unwrap() == first_correction.id)
                .unwrap();
            if receipt(&rows[corrected - 1]).is_some() {
                // Hold the correction while the other streams reach the
                // original declaration's positions.
                if rows[corrected].get_document("delivery").is_err() {
                    let attempt = store
                        .claim_delivery(&first_correction.stream, &export_config.destination())
                        .await
                        .unwrap()
                        .unwrap();
                    assert_eq!(attempt.event.event_id, first_correction.id);
                    assert!(store
                        .finish_delivery(
                            &attempt,
                            DeliveryOutcome::Retry {
                                seconds: 600,
                                reason: "shadow_drill_barrier",
                            }
                        )
                        .await
                        .unwrap());
                } else {
                    assert!(receipt(&rows[corrected]).is_none());
                }
                if manifest
                    .events
                    .iter()
                    .zip(&rows)
                    .filter(|(event, _)| event.stream != first_correction.stream)
                    .all(|(_, row)| receipt(row).is_some())
                {
                    return;
                }
            }
            continue;
        }
        if phase == "events" {
            if let Some(receipts) = receipts {
                write("events.json", &receipts);
                return;
            }
            continue;
        }
        let statements = statements(&database).await;
        for original in &manifest.statements {
            assert!(statements.iter().any(|(observed, _)| observed == original));
        }
        let allocated = statements
            .iter()
            .filter_map(|(statement, _)| {
                let statement =
                    Statement::from_value(serde_json::from_str(&statement.canonical).unwrap())
                        .unwrap();
                (statement.basis == Basis::Allocated)
                    .then_some((statement.sandbox_id, statement.minute_start_ms.0))
            })
            .collect();
        if expected_allocated != allocated {
            continue;
        }
        if let (Some(receipts), Some(statement_receipts)) = (
            receipts,
            statements
                .iter()
                .map(|(_, receipt)| receipt.as_ref())
                .collect::<Option<Vec<_>>>(),
        ) {
            write("receipts.json", &receipts);
            write(
                "statements.json",
                &serde_json::json!({
                    "originals": statements.iter().map(|(original, _)| original).collect::<Vec<_>>(),
                    "receipts": statement_receipts,
                }),
            );
            return;
        }
    }
    panic!("all shadow usage events must have matching durable receipts");
}

fn allocated_minutes(manifest: &Manifest) -> BTreeSet<(String, u64)> {
    let mut minutes = BTreeSet::new();
    for event in &manifest.events {
        let event: serde_json::Value = serde_json::from_str(&event.canonical).unwrap();
        if event["basis"] == "allocated" && event["kind"] == "usage" {
            let sandbox = event["sandbox_id"].as_str().unwrap();
            for fact in event["facts"].as_array().unwrap() {
                minutes.insert((
                    sandbox.into(),
                    fact["bucket_start_ms"].as_str().unwrap().parse().unwrap(),
                ));
            }
        }
    }
    minutes
}

async fn due_statements(database: &Database, due: DateTime) {
    database
        .collection::<Document>(INVENTORY)
        .update_many(
            doc! {"_id.usage_completeness_outbox_v1": {"$exists": true}, "status": "pending"},
            doc! {"$set": {"due_at": due}},
        )
        .await
        .unwrap();
}

async fn drive_statement(exporter: &UsageExporter, database: &Database, manifest: &Manifest) {
    let id = std::env::var("CMA_SHADOW_DRILL_STATEMENT").unwrap();
    let expected = manifest
        .statements
        .iter()
        .find(|statement| statement.id == id)
        .unwrap();
    let namespace = shadow_cases::capture_config().namespace;
    let key = format!("{}/{id}", records::hash(namespace.as_bytes()));
    let filter = doc! {"_id.usage_completeness_outbox_v1": key};
    let rows = crate::store::durability::majority_collection::<Document>(database, INVENTORY);
    let before = rows.find_one(filter.clone()).await.unwrap().unwrap();
    let generation = before.get_i64("generation").unwrap();
    // Delay other claimed rows using the same due-time field as the real worker.
    due_statements(
        database,
        DateTime::from_millis(DateTime::now().timestamp_millis() + 600_000),
    )
    .await;
    let update = rows
        .update_one(
            filter.clone(),
            doc! {"$set": {"due_at": DateTime::from_millis(0)}},
        )
        .await
        .unwrap();
    assert_eq!(update.matched_count, 1);
    let mut cursor = SweepCursor::default();
    for _ in 0..MAX_EVENTS {
        exporter.tick(&mut cursor).await.unwrap();
        let after = rows.find_one(filter.clone()).await.unwrap().unwrap();
        if after.get_i64("generation").unwrap() == generation {
            continue;
        }
        let (frozen, receipt) = statements(database)
            .await
            .into_iter()
            .find(|(original, _)| original.id == id)
            .unwrap();
        assert_eq!(&frozen, expected);
        write(
            &format!("statement-{id}-{generation}.json"),
            &serde_json::json!({
                "id": id, "digest": expected.digest, "receipt": receipt,
                "status": after.get_str("status").unwrap(), "generation": generation + 1,
            }),
        );
        return;
    }
    panic!("expected the worker to attempt the selected completeness statement");
}
