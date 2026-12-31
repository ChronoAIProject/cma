use super::*;
use crate::mongo_store::MongoDocumentStore;
use cma_types::{Authorization, Caller, Capability, SubjectId};

#[test]
fn document_quota_inventory_requires_complete_bounded_exact_unique_sources() {
    let id = uuid::Uuid::new_v4().to_string();
    let source = source("owner", 1, b"source");
    let mut value = serde_json::json!({"schema_version": 1, "activation_id": id, "complete_storage_inventory": true, "writers_drained": true, "objects": [source]});
    let parse = |value: &serde_json::Value| Inventory::parse(&serde_json::to_vec(value).unwrap());
    assert!(parse(&value).is_ok());
    for field in ["complete_storage_inventory", "writers_drained"] {
        value[field] = false.into();
        assert!(parse(&value).is_err());
        value[field] = true.into();
    }
    value["objects"] = serde_json::json!([source, source]);
    assert!(parse(&value).is_err());
    value["objects"] = serde_json::json!([source]);
    value["objects"][0]["bytes"] = 0.into();
    assert!(parse(&value).is_err());
    value["objects"] = serde_json::json!([source]);
    value["schema_version"] = 2.into();
    assert!(parse(&value).is_err());
}

#[test]
fn inventory_counts_two_digests_for_one_document_and_refuses_duplicate_objects() {
    let first = source("owner", 1, b"first");
    let second = source("owner", 1, b"another digest");
    let other_owner = source("another owner", 1, b"first");
    let accepted = [first.clone(), second.clone(), other_owner.clone()];
    let totals = crate::rules::baseline_accounting(&accepted).unwrap();
    assert_eq!(totals.documents.len(), 2);
    assert_eq!(totals.owners[&first.owner_hash], [1, 19, 2]);
    assert_eq!(totals.owners[&other_owner.owner_hash], [1, 5, 1]);
    let id = "00000000-0000-0000-0000-000000000001";
    let parsed = inventory(id, &accepted);
    assert_eq!(parsed.row_count(), 7);

    let mut duplicate = first;
    duplicate.bytes += 1;
    assert!(matches!(
        crate::rules::baseline_accounting(&[
            accepted[0].clone(),
            second.clone(),
            duplicate.clone()
        ]),
        Err(DocumentError::Invalid)
    ));
    let bytes = serde_json::to_vec(&serde_json::json!({
        "schema_version": 1, "activation_id": id,
        "complete_storage_inventory": true, "writers_drained": true,
        "objects": [accepted[0], second, duplicate],
    }))
    .unwrap();
    assert!(matches!(
        Inventory::parse(&bytes),
        Err(DocumentError::Invalid)
    ));
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_baseline_checks_retained_references_before_any_install_and_rejects_wrong_bytes(
) {
    let database = database().await;
    let metadata = Arc::new(MongoDocumentStore::new(
        database.clone(),
        Arc::new(TestHooks),
    ));
    metadata.ensure_indexes().await.unwrap();
    let service = DocumentService::new(
        metadata.clone(),
        Arc::new(memory::MemoryDocumentBlobs::default()),
    );
    let caller = Caller::new(
        SubjectId::new("owner"),
        Authorization::new([Capability::UseOwnSandboxes]),
    );
    let created = service
        .create(
            &caller,
            "legacy",
            CreateDocument {
                title: "Legacy".into(),
                markdown: "retained".into(),
                origin_agent_id: None,
            },
        )
        .await
        .unwrap();
    let quota = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    let id = uuid::Uuid::new_v4().to_string();
    quota.prepare(&id).await.unwrap();
    assert_eq!(
        quota.install(&database, &inventory(&id, &[]), true).await,
        Err(DocumentError::Corrupt)
    );
    assert_eq!(quota.rows.count_documents(doc! {}).await.unwrap(), 1);
    let source = DocumentSourceReservation {
        owner_hash: digest(b"owner"),
        document_id: created.id,
        sha256: created.sha256,
        bytes: created.size_bytes,
    };
    let wrong = DocumentSourceReservation {
        bytes: source.bytes + 1,
        ..source.clone()
    };
    assert_eq!(
        quota
            .install(&database, &inventory(&id, &[wrong]), true)
            .await,
        Err(DocumentError::Corrupt)
    );
    let inventory = inventory(&id, std::slice::from_ref(&source));
    quota.install(&database, &inventory, false).await.unwrap();
    assert_eq!(quota.rows.count_documents(doc! {}).await.unwrap(), 1); // dry-run does not bind or install
    assert_eq!(
        quota.reserve(&source).await,
        Err(DocumentError::Unavailable)
    );
    quota.install(&database, &inventory, true).await.unwrap();
    assert_eq!(usage(&quota, "owner").await, [1, 8, 1]);
    assert!(service
        .source(&caller, &source.document_id, None, None)
        .await
        .is_ok());
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_partial_install_resumes_exact_manifest_and_never_overwrites_a_corrupt_row()
{
    let database = database().await;
    let quota = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    let id = uuid::Uuid::new_v4().to_string();
    quota.prepare(&id).await.unwrap();
    let source = source("owner", 1, b"body");
    let inventory = inventory(&id, std::slice::from_ref(&source));
    database.run_command(doc! {"collMod": QUOTA_COLLECTION, "validator": {"kind": {"$ne": "object"}}, "validationLevel": "strict"}).await.unwrap();
    assert_eq!(
        quota.install(&database, &inventory, true).await,
        Err(DocumentError::Unavailable)
    );
    assert_eq!(quota.rows.count_documents(doc! {}).await.unwrap(), 3); // state, owner, document
    assert_eq!(
        quota.reserve(&source).await,
        Err(DocumentError::Unavailable)
    );
    let changed = self::inventory(&id, &[]);
    assert_eq!(
        quota.install(&database, &changed, true).await,
        Err(DocumentError::Conflict)
    );
    database
        .run_command(doc! {"collMod": QUOTA_COLLECTION, "validator": {}})
        .await
        .unwrap();
    quota.install(&database, &inventory, true).await.unwrap();
    quota.reserve(&source).await.unwrap();
    assert_eq!(usage(&quota, "owner").await, [1, 4, 1]);
    let object = object_row(&source).unwrap();
    quota
        .rows
        .update_one(
            doc! {"_id": object.get_str("_id").unwrap()},
            doc! {"$set": {"bytes": 99_i64}},
        )
        .await
        .unwrap();
    assert_eq!(quota.reserve(&source).await, Err(DocumentError::Corrupt));
    assert_eq!(usage(&quota, "owner").await, [1, 4, 1]);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable MongoDB replica set"]
async fn document_quota_baseline_checks_references_on_both_sides_of_ordered_install() {
    use mongodb::{
        event::{command::CommandEvent, EventHandler},
        options::ClientOptions,
    };
    use std::sync::Mutex;

    #[derive(Debug, PartialEq, Eq)]
    enum Step {
        References,
        Owner,
        Document,
        Object,
        Checkpoint,
        Promote,
    }

    let original = database().await;
    let steps = Arc::new(Mutex::new(Vec::new()));
    let recorded = steps.clone();
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").unwrap();
    let mut options = ClientOptions::parse(uri).await.unwrap();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        let CommandEvent::Started(event) = event else {
            return;
        };
        let step = if event.command.get_str("find").ok() == Some(crate::mongo_store::COLLECTION) {
            Step::References
        } else if event.command.get_str("update").ok() == Some(QUOTA_COLLECTION) {
            let Ok(updates) = event.command.get_array("updates") else {
                return;
            };
            let Some(update) = updates
                .first()
                .and_then(|item| item.as_document())
                .and_then(|item| item.get_document("u").ok())
            else {
                return;
            };
            if let Ok(row) = update.get_document("$setOnInsert") {
                match row.get_str("kind").ok() {
                    Some("owner") => Step::Owner,
                    Some("document") => Step::Document,
                    Some("object") => Step::Object,
                    _ => return,
                }
            } else if update.contains_key("$max") {
                Step::Checkpoint
            } else if update
                .get_document("$set")
                .ok()
                .and_then(|set| set.get_str("phase").ok())
                == Some("ready")
            {
                Step::Promote
            } else {
                return;
            }
        } else {
            return;
        };
        recorded.lock().unwrap().push(step);
    }));
    let database = Client::with_options(options)
        .unwrap()
        .database(original.name());
    let quota = MongoDocumentQuotaStore::new(&database, true, Arc::new(TestHooks));
    let id = uuid::Uuid::new_v4().to_string();
    let inventory = inventory(
        &id,
        &[source("owner", 1, b"first"), source("owner", 1, b"next")],
    );
    quota.prepare(&id).await.unwrap();
    quota.install(&database, &inventory, false).await.unwrap();
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [Step::References]
    );

    quota.install(&database, &inventory, true).await.unwrap();
    assert_eq!(
        std::mem::take(&mut *steps.lock().unwrap()),
        [
            Step::References,
            Step::Owner,
            Step::Document,
            Step::Object,
            Step::Object,
            Step::Checkpoint,
            Step::References,
            Step::Promote,
        ]
    );
    assert_eq!(usage(&quota, "owner").await, [1, 9, 2]);
    quota.install(&database, &inventory, true).await.unwrap();
    assert!(steps.lock().unwrap().is_empty());
    database.drop().await.unwrap();
}
