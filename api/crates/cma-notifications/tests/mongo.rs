use std::{
    sync::{
        atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use cma_notifications::{
    rules::{Audience, CredentialClass},
    service::{AdminAudience, AdminMessage, NotificationLink, RecipientStanding, SendError},
    store::{notification_indexes, AdminAuthority, AutomaticNotifications, MongoNotifications},
};
use cma_types::{Authorization, Caller, Capability, SubjectId};
use mongodb::{
    bson::{doc, DateTime, Document},
    error::{TRANSIENT_TRANSACTION_ERROR, UNKNOWN_TRANSACTION_COMMIT_RESULT},
    event::{command::CommandEvent, EventHandler},
    options::ClientOptions,
    Client, ClientSession, Database,
};

// MongoDB 8.0 src/mongo/base/error_codes.yml names code 64 WriteConcernFailed.
const WRITE_CONCERN_FAILED: i32 = 64;

struct Authority {
    recipients: AtomicU64,
    last_broadcast_cutoff: AtomicI64,
    recipient_erasing: AtomicBool,
    recipient_fence_unavailable: AtomicBool,
    directory_unavailable: AtomicBool,
    sender_fences: AtomicU64,
}

async fn prepare_collection_indexes(database: &Database) {
    for (collection, indexes) in notification_indexes() {
        database.create_collection(collection).await.unwrap();
        if !indexes.is_empty() {
            database
                .collection::<Document>(collection)
                .create_indexes(indexes)
                .await
                .unwrap();
        }
    }
}

#[async_trait]
impl AdminAuthority for Authority {
    async fn fence(
        &self,
        subject: &SubjectId,
        _: &mut ClientSession,
    ) -> mongodb::error::Result<RecipientStanding> {
        if subject.as_str() == "admin" {
            self.sender_fences.fetch_add(1, Ordering::SeqCst);
        }
        if subject.as_str() != "recipient" {
            return Ok(RecipientStanding::Clear);
        }
        if self.recipient_fence_unavailable.load(Ordering::SeqCst) {
            return Err(mongodb::error::Error::custom("fixture Account unavailable"));
        }
        if self.recipient_erasing.load(Ordering::SeqCst) {
            Ok(RecipientStanding::Erasing)
        } else {
            Ok(RecipientStanding::Clear)
        }
    }

    async fn count(
        &self,
        audience: Audience<'_>,
        _: &mut ClientSession,
    ) -> mongodb::error::Result<u64> {
        Ok(match audience {
            Audience::Direct("recipient") => 1,
            Audience::Direct(_) => 0,
            Audience::Broadcast(cutoff) => {
                self.last_broadcast_cutoff.store(cutoff, Ordering::SeqCst);
                self.recipients.load(Ordering::SeqCst)
            }
        })
    }

    async fn registration(
        &self,
        subject: &SubjectId,
        _: &mut ClientSession,
    ) -> mongodb::error::Result<Option<(String, i64)>> {
        if self.directory_unavailable.load(Ordering::SeqCst) {
            return Err(mongodb::error::Error::custom(
                "fixture directory unavailable",
            ));
        }
        Ok(match subject.as_str() {
            "recipient" | "second" => Some((subject.as_str().into(), 0)),
            "late" => Some(("late".into(), i64::MAX)),
            _ => None,
        })
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn admin_send_requires_a_live_preview_and_replays_the_original() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB fixture URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "notification_test_{}",
        uuid::Uuid::new_v4().simple()
    ));
    prepare_collection_indexes(&database).await;
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    let authority = Arc::new(Authority {
        recipients: AtomicU64::new(8),
        last_broadcast_cutoff: AtomicI64::new(0),
        recipient_erasing: AtomicBool::new(false),
        recipient_fence_unavailable: AtomicBool::new(false),
        directory_unavailable: AtomicBool::new(false),
        sender_fences: AtomicU64::new(0),
    });
    let store = MongoNotifications::new(&database, authority.clone());
    let admin = Caller::new(
        SubjectId::new("admin"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let other = Caller::new(
        SubjectId::new("other"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let unauthorized = Caller::new(SubjectId::new("admin"), Authorization::none());
    let message = AdminMessage {
        target: AdminAudience::Broadcast,
        text: "Maintenance begins at noon".into(),
        link: None,
    };
    let preview = store
        .preview_admin(&admin, message.target.clone(), now)
        .await
        .unwrap();
    assert_eq!((preview.recipients, preview.expires_at), (8, now + 600));
    let commands = database.collection::<Document>("notification_commands");
    let preview_slot = doc! { "_id": { "kind": "preview", "actor": "admin" } };
    let retained_preview = commands
        .find_one(preview_slot.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained_preview.get_str("id").unwrap(), preview.id);
    assert_eq!(retained_preview.get_str("actor").unwrap(), "admin");
    assert_eq!(retained_preview.get_i64("recipients").unwrap(), 8);
    assert_eq!(retained_preview.get_i64("cutoff").unwrap(), now);
    assert_eq!(
        retained_preview
            .get_datetime("expires_at")
            .unwrap()
            .timestamp_millis(),
        (now + 600) * 1000
    );
    authority
        .recipients
        .store(i64::MAX as u64 + 1, Ordering::SeqCst);
    assert_eq!(
        store
            .preview_admin(&admin, message.target.clone(), now)
            .await,
        Err(SendError::Corrupt)
    );
    assert_eq!(
        commands.find_one(preview_slot.clone()).await.unwrap(),
        Some(retained_preview)
    );
    authority.recipients.store(8, Ordering::SeqCst);
    commands
        .update_one(
            preview_slot.clone(),
            doc! { "$set": { "recipients": -1_i64 } },
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .send_admin(&admin, "message", &preview.id, &message, now + 600)
            .await,
        Err(SendError::Corrupt)
    );
    assert_eq!(
        store
            .send_admin(&admin, "message", "superseded", &message, now)
            .await,
        Err(SendError::Reconfirm)
    );
    commands
        .update_one(preview_slot, doc! { "$set": { "recipients": 8_i64 } })
        .await
        .unwrap();
    assert_eq!(
        store
            .send_admin(&unauthorized, "message", &preview.id, &message, now)
            .await,
        Err(SendError::Forbidden)
    );
    assert_eq!(
        store
            .send_admin(&other, "message", &preview.id, &message, now)
            .await,
        Err(SendError::Reconfirm)
    );
    assert_eq!(
        store
            .send_admin(&admin, "message", &preview.id, &message, now + 600)
            .await,
        Err(SendError::Reconfirm)
    );
    authority.recipients.store(9, Ordering::SeqCst);
    assert_eq!(
        store
            .send_admin(&admin, "message", &preview.id, &message, now)
            .await,
        Err(SendError::Reconfirm)
    );
    let previous = preview.id;
    authority.recipients.store(0, Ordering::SeqCst);
    assert_eq!(
        store
            .send_admin(&admin, "message", &previous, &message, now)
            .await,
        Err(SendError::Reconfirm)
    );
    let empty = store
        .preview_admin(&admin, message.target.clone(), now)
        .await
        .unwrap();
    assert_eq!(
        store
            .send_admin(&admin, "message", &empty.id, &message, now)
            .await,
        Err(SendError::NoRecipients)
    );
    authority.recipients.store(9, Ordering::SeqCst);
    let preview = store
        .preview_admin(&admin, message.target.clone(), now)
        .await
        .unwrap();
    assert_eq!(
        store
            .send_admin(&admin, "message", &previous, &message, now)
            .await,
        Err(SendError::Reconfirm)
    );
    let left = store.send_admin(&admin, "message", &preview.id, &message, now + 1);
    let right = store.send_admin(&admin, "message", &preview.id, &message, now + 1);
    let (left, right) = tokio::join!(left, right);
    let id = left.unwrap();
    assert_eq!(right, Ok(id.clone()));
    assert_eq!(authority.last_broadcast_cutoff.load(Ordering::SeqCst), now);
    assert_eq!(
        commands
            .find_one(doc! { "_id": { "kind": "send", "actor": "admin", "key": "message" } })
            .await
            .unwrap()
            .unwrap()
            .get_str("item_id")
            .unwrap(),
        id,
    );

    let items = database.collection::<Document>("notifications");
    let published = items.find_one(doc! { "_id": &id }).await.unwrap().unwrap();
    assert_eq!(published.get_i64("position").unwrap(), 1);
    assert_eq!(
        published.get_document("audience").unwrap(),
        &doc! {"kind": "broadcast", "value": now}
    );
    assert_eq!(
        items
            .count_documents(doc! { "audience.kind": "broadcast" })
            .await
            .unwrap(),
        1
    );
    authority.recipients.store(0, Ordering::SeqCst);
    assert_eq!(
        store
            .send_admin(&admin, "message", "missing", &message, now + 1)
            .await,
        Ok(id)
    );
    let changed = AdminMessage {
        text: "Different message".into(),
        ..message
    };
    assert_eq!(
        store
            .send_admin(&admin, "message", "missing", &changed, now + 1)
            .await,
        Err(SendError::Conflict)
    );

    let direct = AdminMessage {
        target: AdminAudience::Direct("recipient".into()),
        text: "Maintenance".into(),
        link: Some(NotificationLink::PlatformSettings),
    };
    let preview = store
        .preview_admin(&admin, direct.target.clone(), now)
        .await
        .unwrap();
    assert_eq!(preview.recipients, 1);
    authority.recipient_erasing.store(true, Ordering::SeqCst);
    assert_eq!(
        store
            .send_admin(&admin, "direct", &preview.id, &direct, now)
            .await,
        Err(SendError::Forbidden)
    );
    assert_eq!(
        items
            .count_documents(doc! { "audience.kind": "direct" })
            .await
            .unwrap(),
        0
    );

    authority.recipient_erasing.store(false, Ordering::SeqCst);
    authority
        .recipient_fence_unavailable
        .store(true, Ordering::SeqCst);
    assert_eq!(
        store
            .send_admin(&admin, "direct", &preview.id, &direct, now)
            .await,
        Err(SendError::Unavailable)
    );
    authority
        .recipient_fence_unavailable
        .store(false, Ordering::SeqCst);

    let allocator = doc! { "_id": "inbox_sequence" };
    items
        .update_one(allocator.clone(), doc! { "$set": { "position": 1.5_f64 } })
        .await
        .unwrap();
    assert_eq!(
        store
            .send_admin(&admin, "direct", &preview.id, &direct, now)
            .await,
        Err(SendError::Corrupt)
    );
    assert_eq!(
        items
            .find_one(allocator.clone())
            .await
            .unwrap()
            .unwrap()
            .get_f64("position")
            .unwrap(),
        1.5
    );
    items
        .update_one(allocator, doc! { "$set": { "position": 1_i64 } })
        .await
        .unwrap();

    let direct_id = store
        .send_admin(&admin, "direct", &preview.id, &direct, now)
        .await
        .unwrap();
    let published = items
        .find_one(doc! { "_id": &direct_id })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(published.get_i64("position").unwrap(), 2);
    assert_eq!(
        published.get_document("audience").unwrap(),
        &doc! {"kind": "direct", "value": "recipient"}
    );
    assert_eq!(published.get_str("sender").unwrap(), "admin");
    assert_eq!(published.get_str("text").unwrap(), "Maintenance");
    assert_eq!(
        published.get_document("link").unwrap(),
        &doc! {"kind": "platform_settings"}
    );
    assert!(!published.get_bool("withdrawn").unwrap());
    assert_eq!(
        published
            .get_datetime("created_at")
            .unwrap()
            .timestamp_millis(),
        now * 1000
    );
    assert_eq!(
        published
            .get_datetime("expires_at")
            .unwrap()
            .timestamp_millis(),
        (now + 2_592_000) * 1000
    );
    let retained_slot = doc! { "_id": { "kind": "send", "actor": "admin", "key": "direct" } };
    let retained = commands
        .find_one(retained_slot.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.get_str("actor").unwrap(), "admin");
    assert_eq!(retained.get_str("key").unwrap(), "direct");
    assert_eq!(retained.get_str("item_id").unwrap(), direct_id);
    assert_eq!(retained.get_str("recipient").unwrap(), "recipient");
    assert_eq!(
        retained.get_str("payload").unwrap(),
        r#"{"target":{"kind":"direct","recipient":"recipient"},"text":"Maintenance","link":{"kind":"platform_settings"}}"#
    );
    assert_eq!(
        retained
            .get_datetime("recorded_at")
            .unwrap()
            .timestamp_millis(),
        now * 1000
    );
    assert_eq!(
        retained
            .get_datetime("expires_at")
            .unwrap()
            .timestamp_millis(),
        (now + 3_196_800) * 1000
    );
    assert_eq!(
        store
            .send_admin(&admin, "direct", "missing", &direct, now)
            .await,
        Ok(direct_id)
    );

    commands
        .update_one(retained_slot.clone(), doc! { "$set": { "actor": "other" } })
        .await
        .unwrap();
    assert_eq!(
        store
            .send_admin(&admin, "direct", "missing", &direct, now + 37 * 86_400)
            .await,
        Err(SendError::Corrupt)
    );
    commands
        .update_one(
            retained_slot,
            doc! { "$set": { "actor": "admin", "key": "other" } },
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .send_admin(&admin, "direct", "missing", &direct, now)
            .await,
        Err(SendError::Corrupt)
    );
    assert_eq!(
        items
            .count_documents(doc! { "audience.kind": "direct" })
            .await
            .unwrap(),
        1
    );

    let send_at = now + 120;
    let live = DateTime::from_millis((now + 3600) * 1000);
    let fixtures = (0..98).map(|index| {
        doc! {
            "_id": format!("capacity-{index}"),
            "audience": { "kind": "direct", "value": "recipient" },
            "expires_at": live,
            "withdrawn": false,
        }
    });
    items
        .insert_many(fixtures.chain([
            doc! {
                "_id": "withdrawn",
                "audience": { "kind": "direct", "value": "recipient" },
                "expires_at": live,
                "withdrawn": true,
            },
            doc! {
                "_id": "at-expiry",
                "audience": { "kind": "direct", "value": "recipient" },
                "expires_at": DateTime::from_millis(send_at * 1000),
                "withdrawn": false,
            },
            doc! {
                "_id": "other-direct",
                "audience": { "kind": "direct", "value": "other" },
                "expires_at": live,
                "withdrawn": false,
            },
        ]))
        .await
        .unwrap();
    let last_allowed = store
        .send_admin(&admin, "capacity-allowed", &preview.id, &direct, send_at)
        .await
        .unwrap();
    assert_eq!(
        items
            .find_one(doc! { "_id": last_allowed })
            .await
            .unwrap()
            .unwrap()
            .get_i64("position")
            .unwrap(),
        3
    );
    assert_eq!(
        store
            .send_admin(&admin, "capacity-refused", &preview.id, &direct, send_at)
            .await,
        Err(SendError::Capacity)
    );
    assert_eq!(
        commands
            .count_documents(doc! { "_id.key": "capacity-refused" })
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        items
            .find_one(doc! { "_id": "inbox_sequence" })
            .await
            .unwrap()
            .unwrap()
            .get_i64("position")
            .unwrap(),
        3
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set with test failpoints"]
async fn admin_send_retries_only_confirmed_abort_within_five_attempts() {
    // MongoDB 8.0 src/mongo/base/error_codes.yml names codes 2 and 112.
    const BAD_VALUE: i32 = 2;
    const WRITE_CONFLICT: i32 = 112;

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB fixture URI");
    let database_name = format!("notification_retry_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let controls = Client::with_options(options.clone())
        .unwrap()
        .database("admin");
    options.app_name = Some(database_name.clone());
    let commands_seen = Arc::new(Mutex::new(Vec::new()));
    let allocations = Arc::new(Mutex::new(Vec::new()));
    let observed = commands_seen.clone();
    let observed_allocations = allocations.clone();
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(event) = event {
            if event.command_name == "findAndModify" {
                observed_allocations.lock().unwrap().push(event.command);
            }
            if matches!(
                event.command_name.as_str(),
                "findAndModify" | "insert" | "update" | "abortTransaction"
            ) {
                observed.lock().unwrap().push(event.command_name);
            }
        }
    }));
    let client = Client::with_options(options).unwrap();
    let database = client.database(&database_name);
    prepare_collection_indexes(&database).await;
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    let authority = Arc::new(Authority {
        recipients: AtomicU64::new(2),
        last_broadcast_cutoff: AtomicI64::new(0),
        recipient_erasing: AtomicBool::new(false),
        recipient_fence_unavailable: AtomicBool::new(false),
        directory_unavailable: AtomicBool::new(false),
        sender_fences: AtomicU64::new(0),
    });
    let store = MongoNotifications::new(&database, authority.clone());
    let admin = Caller::new(
        SubjectId::new("admin"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let message = AdminMessage {
        target: AdminAudience::Broadcast,
        text: "Maintenance begins at noon".into(),
        link: None,
    };
    controls
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": "alwaysOn",
            "data": {
                "appName": &database_name,
                "failCommands": ["commitTransaction"],
                "writeConcernError": {
                    "code": WRITE_CONCERN_FAILED,
                    "errmsg": "fixture did not acknowledge the preview commit",
                },
                "errorLabels": [UNKNOWN_TRANSACTION_COMMIT_RESULT],
            },
        })
        .await
        .unwrap();
    let unresolved_preview = store
        .preview_admin(&admin, message.target.clone(), now)
        .await;
    controls
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(unresolved_preview, Err(SendError::Unavailable));
    let commands = database.collection::<Document>("notification_commands");
    let preview_slot = doc! {"_id": {"kind": "preview", "actor": "admin"}};
    let first = commands
        .find_one(preview_slot.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.get_i64("recipients").unwrap(), 2);
    assert_eq!(authority.sender_fences.load(Ordering::SeqCst), 1);
    let items = database.collection::<Document>("notifications");
    assert_eq!(items.count_documents(doc! {}).await.unwrap(), 0);

    let preview = store
        .preview_admin(&admin, message.target.clone(), now)
        .await
        .unwrap();
    let replaced = commands.find_one(preview_slot).await.unwrap().unwrap();
    assert_ne!(first.get_str("id").unwrap(), preview.id);
    assert_eq!(replaced.get_str("id").unwrap(), preview.id);
    assert_eq!(authority.sender_fences.load(Ordering::SeqCst), 2);
    authority.sender_fences.store(0, Ordering::SeqCst);
    controls
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 5_i32},
            "data": {
                "appName": &database_name,
                "failCommands": ["findAndModify"],
                "errorCode": WRITE_CONFLICT,
                "errorLabels": [TRANSIENT_TRANSACTION_ERROR],
            },
        })
        .await
        .unwrap();
    let exhausted = store
        .send_admin(&admin, "exhausted", &preview.id, &message, now)
        .await;
    controls
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(exhausted, Err(SendError::Unavailable));
    assert_eq!(authority.sender_fences.swap(0, Ordering::SeqCst), 5);
    assert_eq!(items.count_documents(doc! {}).await.unwrap(), 0);

    controls
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": {"times": 1_i32},
            "data": {
                "appName": &database_name,
                "failCommands": ["update"],
                "errorCode": BAD_VALUE,
            },
        })
        .await
        .unwrap();
    commands_seen.lock().unwrap().clear();
    let rejected = store
        .send_admin(&admin, "command-write-error", &preview.id, &message, now)
        .await;
    controls
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(rejected, Err(SendError::Unavailable));
    assert_eq!(authority.sender_fences.swap(0, Ordering::SeqCst), 1);
    assert_eq!(
        *commands_seen.lock().unwrap(),
        ["findAndModify", "insert", "update", "abortTransaction"]
    );
    {
        let observed = allocations.lock().unwrap();
        assert_eq!(observed.len(), 6);
        for command in observed.iter() {
            assert_eq!(command.get_str("findAndModify").unwrap(), "notifications");
            assert_eq!(
                command.get_document("query").unwrap(),
                &doc! {"_id": "inbox_sequence"}
            );
            assert_eq!(
                command.get_document("update").unwrap(),
                &doc! {"$inc": {"position": 1_i64}}
            );
            assert!(command.get_bool("upsert").unwrap());
            assert!(command.get_bool("new").unwrap());
        }
    }
    assert_eq!(items.count_documents(doc! {}).await.unwrap(), 0);
    assert_eq!(
        commands
            .count_documents(doc! {"_id.kind": "send"})
            .await
            .unwrap(),
        0
    );

    controls
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": "alwaysOn",
            "data": {
                "appName": &database_name,
                "failCommands": ["commitTransaction"],
                "writeConcernError": {
                    "code": WRITE_CONCERN_FAILED,
                    "errmsg": "fixture did not acknowledge the commit",
                },
                "errorLabels": [UNKNOWN_TRANSACTION_COMMIT_RESULT],
            },
        })
        .await
        .unwrap();
    let uncertain = store
        .send_admin(&admin, "uncertain", &preview.id, &message, now)
        .await;
    controls
        .run_command(doc! {"configureFailPoint": "failCommand", "mode": "off"})
        .await
        .unwrap();
    assert_eq!(uncertain, Err(SendError::Unavailable));
    assert_eq!(authority.sender_fences.load(Ordering::SeqCst), 1);

    let retained = items
        .find_one(doc! {"audience.kind": "broadcast"})
        .await
        .unwrap()
        .unwrap();
    let item_id = retained.get_str("_id").unwrap();
    assert_eq!(retained.get_i64("position").unwrap(), 1);
    assert_eq!(
        store
            .send_admin(&admin, "uncertain", "missing", &message, now)
            .await,
        Ok(item_id.to_owned()),
    );
    assert_eq!(
        items
            .count_documents(doc! {"audience.kind": "broadcast"})
            .await
            .unwrap(),
        1,
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn presentation_receipt_index_keeps_browser_and_key_unique() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB fixture URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "notification_receipts_{}",
        uuid::Uuid::new_v4().simple()
    ));
    prepare_collection_indexes(&database).await;
    let receipts = database.collection::<Document>("notification_receipts");
    let cause = doc! {"sandbox": "sandbox-1", "cycle": 7_i64, "reminder": 2_i32};
    let browser = doc! {"recipient": "owner", "cause": &cause, "channel": "in_app",
    "credential_class": "person_browser", "first_presented_at": 41_i64};
    let key = doc! {"recipient": "owner", "cause": &cause, "channel": "in_app",
    "credential_class": "key", "first_presented_at": 40_i64};
    receipts.insert_one(key).await.unwrap();
    receipts.insert_one(browser.clone()).await.unwrap();
    let mut duplicate = browser;
    duplicate.insert("first_presented_at", 99_i64);
    let error = receipts.insert_one(duplicate).await.unwrap_err();
    assert!(cma_kit_mongo::transactions::is_duplicate_key(&error));
    assert_eq!(
        receipts
            .find_one(doc! {"credential_class": "person_browser"})
            .await
            .unwrap()
            .unwrap()
            .get_i64("first_presented_at")
            .unwrap(),
        41
    );
    assert_eq!(receipts.count_documents(doc! {}).await.unwrap(), 2);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn admin_presentation_keeps_first_time_for_each_verified_class() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB fixture URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "notification_presentation_{}",
        uuid::Uuid::new_v4().simple()
    ));
    prepare_collection_indexes(&database).await;
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    let clock = now * 1000;
    let authority = Arc::new(Authority {
        recipients: AtomicU64::new(1),
        last_broadcast_cutoff: AtomicI64::new(0),
        recipient_erasing: AtomicBool::new(false),
        recipient_fence_unavailable: AtomicBool::new(false),
        directory_unavailable: AtomicBool::new(false),
        sender_fences: AtomicU64::new(0),
    });
    let store = MongoNotifications::new(&database, authority.clone());
    let admin = Caller::new(
        SubjectId::new("admin"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let message = AdminMessage {
        target: AdminAudience::Broadcast,
        text: "An update".into(),
        link: None,
    };
    let preview = store
        .preview_admin(&admin, message.target.clone(), now)
        .await
        .unwrap();
    let item = store
        .send_admin(&admin, "first-presentation", &preview.id, &message, now)
        .await
        .unwrap();
    let pending = store
        .send_admin(&admin, "concurrent-withdrawal", &preview.id, &message, now)
        .await
        .unwrap();
    let recipient = SubjectId::new("recipient");
    let member_after_cutoff = SubjectId::new("late");
    let key = CredentialClass::Key;
    let browser = CredentialClass::PersonBrowser;
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, "inbox_sequence", clock)
            .await,
        Ok(None)
    );
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, "missing", clock)
            .await,
        Ok(None)
    );
    assert_eq!(
        store
            .present_admin_item(&member_after_cutoff, browser, &item, clock)
            .await,
        Ok(None)
    );
    authority.recipient_erasing.store(true, Ordering::SeqCst);
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, &item, clock)
            .await,
        Err(SendError::Forbidden)
    );
    authority.recipient_erasing.store(false, Ordering::SeqCst);
    assert_eq!(
        store
            .present_admin_item(&recipient, key, &item, clock + 40)
            .await,
        Ok(Some(clock + 40))
    );
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, &item, clock + 55)
            .await,
        Ok(Some(clock + 55))
    );
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, &item, clock + 80)
            .await,
        Ok(Some(clock + 55))
    );
    let receipts = database.collection::<Document>("notification_receipts");
    let predicate = doc! {"recipient": "recipient", "cause": &item, "channel": "in_app", "credential_class": "person_browser"};
    let row = receipts.find_one(predicate.clone()).await.unwrap().unwrap();
    let time = |field| row.get_datetime(field).unwrap().timestamp_millis();
    assert_eq!(time("first_presented_at"), clock + 55);
    assert_eq!(time("expires_at"), clock + 30 * 86_400_000);
    authority
        .directory_unavailable
        .store(true, Ordering::SeqCst);
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, &item, clock + 81)
            .await,
        Err(SendError::Unavailable)
    );
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, &item, time("expires_at"))
            .await,
        Ok(None)
    );
    authority
        .directory_unavailable
        .store(false, Ordering::SeqCst);
    assert_eq!(receipts.count_documents(doc! {}).await.unwrap(), 2);
    receipts
        .update_one(
            predicate.clone(),
            doc! { "$set": { "first_presented_at": "malformed" } },
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, &item, clock + 85)
            .await,
        Err(SendError::Corrupt)
    );
    assert_eq!(
        receipts
            .find_one(predicate)
            .await
            .unwrap()
            .unwrap()
            .get_str("first_presented_at")
            .unwrap(),
        "malformed"
    );

    let items = database.collection::<Document>("notifications");
    items
        .update_one(
            doc! { "_id": &item },
            doc! { "$set": { "withdrawn": true } },
        )
        .await
        .unwrap();
    authority
        .directory_unavailable
        .store(true, Ordering::SeqCst);
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, &item, clock + 90)
            .await,
        Ok(None)
    );
    authority
        .directory_unavailable
        .store(false, Ordering::SeqCst);

    let mut withdrawal = client.start_session().await.unwrap();
    withdrawal.start_transaction().await.unwrap();
    items
        .update_one(
            doc! { "_id": &pending },
            doc! { "$set": { "withdrawn": true } },
        )
        .session(&mut withdrawal)
        .await
        .unwrap();
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, &pending, clock + 90)
            .await,
        Err(SendError::Unavailable)
    );
    withdrawal.commit_transaction().await.unwrap();
    assert_eq!(
        store
            .present_admin_item(&recipient, browser, &pending, clock + 90)
            .await,
        Ok(None)
    );
    assert_eq!(
        receipts
            .count_documents(doc! { "cause": pending })
            .await
            .unwrap(),
        0
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set with test failpoints"]
async fn admin_withdrawal_fences_presentation_and_replays_after_pruning() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB fixture URI");
    let database_name = format!("notification_withdrawal_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    let controls = Client::with_options(options.clone())
        .unwrap()
        .database("admin");
    options.app_name = Some(database_name.clone());
    let client = Client::with_options(options).unwrap();
    let database = client.database(&database_name);
    prepare_collection_indexes(&database).await;
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    let clock = now * 1000;
    let store = MongoNotifications::new(
        &database,
        Arc::new(Authority {
            recipients: AtomicU64::new(2),
            last_broadcast_cutoff: AtomicI64::new(0),
            recipient_erasing: AtomicBool::new(false),
            recipient_fence_unavailable: AtomicBool::new(false),
            directory_unavailable: AtomicBool::new(false),
            sender_fences: AtomicU64::new(0),
        }),
    );
    let admin = Caller::new(
        SubjectId::new("admin"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let reader = Caller::new(SubjectId::new("recipient"), Authorization::none());
    let message = AdminMessage {
        target: AdminAudience::Broadcast,
        text: "An update".into(),
        link: None,
    };
    let preview = store
        .preview_admin(&admin, message.target.clone(), now)
        .await
        .unwrap();
    let first = store
        .send_admin(&admin, "shared", &preview.id, &message, now)
        .await
        .unwrap();
    let second = store
        .send_admin(&admin, "other", &preview.id, &message, now)
        .await
        .unwrap();
    assert_eq!(
        store.withdraw_admin(&reader, "", &first, clock).await,
        Err(SendError::Forbidden)
    );
    assert_eq!(
        store
            .withdraw_admin(&admin, "missing", "absent", clock)
            .await,
        Ok(None)
    );
    let browser = CredentialClass::PersonBrowser;
    assert_eq!(
        store
            .present_admin_item(&reader.subject, browser, &first, clock + 1)
            .await,
        Ok(Some(clock + 1))
    );
    assert_eq!(
        store
            .withdraw_admin(&admin, "shared", &first, clock + 2)
            .await,
        Ok(Some(first.clone()))
    );
    assert_eq!(
        store
            .withdraw_admin(&admin, "another-key", &first, clock + 3)
            .await,
        Ok(Some(first.clone()))
    );
    assert_eq!(
        store
            .withdraw_admin(&admin, "shared", &second, clock + 4)
            .await,
        Err(SendError::Conflict)
    );
    assert_eq!(
        store
            .present_admin_item(&reader.subject, browser, &first, clock + 5)
            .await,
        Ok(None)
    );
    assert_eq!(
        store
            .present_admin_item(&SubjectId::new("second"), browser, &first, clock + 5)
            .await,
        Ok(None)
    );

    let receipts = database.collection::<Document>("notification_receipts");
    assert_eq!(
        receipts
            .count_documents(doc! { "cause": &first })
            .await
            .unwrap(),
        1
    );
    let items = database.collection::<Document>("notifications");
    let retained = items
        .find_one(doc! { "_id": &first })
        .await
        .unwrap()
        .unwrap();
    assert!(retained.get_bool("withdrawn").unwrap());
    assert_eq!(
        retained
            .get_datetime("expires_at")
            .unwrap()
            .timestamp_millis(),
        clock + 2_592_000_000
    );
    assert!(!items
        .find_one(doc! { "_id": &second })
        .await
        .unwrap()
        .unwrap()
        .get_bool("withdrawn")
        .unwrap());
    let commands = database.collection::<Document>("notification_commands");
    let withdraw_key = doc! { "_id": { "kind": "withdraw", "actor": "admin", "key": "shared" } };
    let audit = commands.find_one(withdraw_key).await.unwrap().unwrap();
    assert_eq!(audit.get_str("item_id").unwrap(), first);
    assert_eq!(
        audit.get_datetime("expires_at").unwrap().timestamp_millis(),
        clock + 3_196_800_002
    );
    assert_eq!(
        commands
            .count_documents(doc! { "key": "shared" })
            .await
            .unwrap(),
        2
    );

    // Reject only this audit write, after the transaction has updated the item.
    let second_item = doc! { "_id": &second };
    let second_before = items.find_one(second_item.clone()).await.unwrap().unwrap();
    let rejected_audit =
        doc! { "_id": { "kind": "withdraw", "actor": "admin", "key": "rollback" } };
    database
        .run_command(doc! {
            "collMod": "notification_commands",
            "validator": { "$nor": [{ "_id.kind": "withdraw", "_id.key": "rollback" }] },
        })
        .await
        .unwrap();
    assert_eq!(
        store
            .withdraw_admin(&admin, "rollback", &second, clock + 6)
            .await,
        Err(SendError::Unavailable)
    );
    assert_eq!(
        items.find_one(second_item.clone()).await.unwrap(),
        Some(second_before)
    );
    assert!(commands
        .find_one(rejected_audit.clone())
        .await
        .unwrap()
        .is_none());
    database
        .run_command(doc! { "collMod": "notification_commands", "validator": {} })
        .await
        .unwrap();
    assert_eq!(
        store
            .withdraw_admin(&admin, "rollback", &second, clock + 7)
            .await,
        Ok(Some(second))
    );
    let accepted = items.find_one(second_item).await.unwrap().unwrap();
    assert!(accepted.get_bool("withdrawn").unwrap());
    assert!(commands.find_one(rejected_audit).await.unwrap().is_some());

    items.delete_one(doc! { "_id": &first }).await.unwrap();
    assert_eq!(
        store
            .withdraw_admin(&admin, "shared", &first, clock + 8)
            .await,
        Ok(Some(first.clone()))
    );
    assert_eq!(
        store
            .send_admin(&admin, "shared", &preview.id, &message, now + 1)
            .await,
        Ok(first)
    );

    let third = store
        .send_admin(&admin, "third", &preview.id, &message, now + 1)
        .await
        .unwrap();
    controls
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": "alwaysOn",
            "data": {
                "appName": &database_name,
                "failCommands": ["commitTransaction"],
                "writeConcernError": {
                    "code": WRITE_CONCERN_FAILED,
                    "errmsg": "fixture did not acknowledge the withdrawal commit",
                },
                "errorLabels": [UNKNOWN_TRANSACTION_COMMIT_RESULT],
            },
        })
        .await
        .unwrap();
    let uncertain = store
        .withdraw_admin(&admin, "uncertain", &third, clock + 1_001)
        .await;
    controls
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    assert_eq!(uncertain, Err(SendError::Unavailable));
    let third_item = doc! { "_id": &third };
    let uncertain_audit =
        doc! { "_id": { "kind": "withdraw", "actor": "admin", "key": "uncertain" } };
    let retained_item = items.find_one(third_item.clone()).await.unwrap().unwrap();
    assert!(retained_item.get_bool("withdrawn").unwrap());
    let retained_audit = commands
        .find_one(uncertain_audit.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained_audit.get_str("item_id").unwrap(), third);
    assert_eq!(
        retained_audit
            .get_datetime("recorded_at")
            .unwrap()
            .timestamp_millis(),
        clock + 1_001
    );
    assert_eq!(
        store
            .withdraw_admin(&admin, "uncertain", &third, clock + 1_002)
            .await,
        Ok(Some(third))
    );
    assert_eq!(
        items.find_one(third_item).await.unwrap(),
        Some(retained_item)
    );
    assert_eq!(
        commands.find_one(uncertain_audit).await.unwrap(),
        Some(retained_audit)
    );
    database.drop().await.unwrap();
}

async fn automatic_notice_fixture() -> (Client, Database, AutomaticNotifications) {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB fixture URI");
    let database_name = format!("notification_trigger_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(database_name.clone());
    let client = Client::with_options(options).unwrap();
    let database = client.database(&database_name);
    prepare_collection_indexes(&database).await;
    database.create_collection("cause_fixture").await.unwrap();
    let store = AutomaticNotifications::new(&database);
    (client, database, store)
}

async fn write_approval_notice(
    store: &AutomaticNotifications,
    session: &mut ClientSession,
    owner: &str,
    request: &str,
) -> mongodb::error::Result<()> {
    use cma_notifications::triggers::{
        AutomaticAction, AutomaticCause, AutomaticTrigger, AvailableAction,
    };

    store
        .stage_automatic_notice(
            session,
            owner,
            AutomaticTrigger::AgentApproval {
                agent: "agent-1",
                request,
            },
            Some(AvailableAction {
                subject: owner,
                cause: AutomaticCause::Approval {
                    agent: "agent-1",
                    request,
                },
                action: AutomaticAction::ReviewApproval,
            }),
        )
        .await
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set with test failpoints"]
async fn automatic_notice_retries_with_its_aborted_cause() {
    let (client, database, store) = automatic_notice_fixture().await;
    let causes = database.collection::<Document>("cause_fixture");
    let notices = database.collection::<Document>("notifications");
    let mut session = client.start_session().await.unwrap();

    // MongoDB 8.0 src/mongo/base/error_codes.yml names code 112 WriteConflict.
    const WRITE_CONFLICT: i32 = 112;
    let controls = client.database("admin");
    controls
        .run_command(doc! {
            "configureFailPoint": "failCommand",
            "mode": { "times": 1_i32 },
            "data": {
                "appName": database.name(),
                "failCommands": ["update"],
                "errorCode": WRITE_CONFLICT,
                "errorLabels": [TRANSIENT_TRANSACTION_ERROR],
            },
        })
        .await
        .unwrap();

    session.start_transaction().await.unwrap();
    causes
        .insert_one(doc! { "_id": "approval-1" })
        .session(&mut session)
        .await
        .unwrap();
    let failed = write_approval_notice(&store, &mut session, "recipient", "approval-1").await;
    controls
        .run_command(doc! { "configureFailPoint": "failCommand", "mode": "off" })
        .await
        .unwrap();
    assert!(failed
        .unwrap_err()
        .contains_label(TRANSIENT_TRANSACTION_ERROR));
    session.abort_transaction().await.unwrap();
    assert_eq!(causes.count_documents(doc! {}).await.unwrap(), 0);
    assert_eq!(notices.count_documents(doc! {}).await.unwrap(), 0);

    session.start_transaction().await.unwrap();
    causes
        .insert_one(doc! { "_id": "approval-1" })
        .session(&mut session)
        .await
        .unwrap();
    write_approval_notice(&store, &mut session, "recipient", "approval-1")
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    assert_eq!(causes.count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(notices.count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(
        notices.find_one(doc! {}).await.unwrap(),
        Some(doc! {
            "_id": { "kind": "agent_approval_needed", "object": "agent-1", "cause": "approval-1" },
            "recipient": "recipient",
            "personal_number": 1_i64,
        })
    );
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn existing_automatic_notice_leaves_the_cause_committable() {
    let (client, database, store) = automatic_notice_fixture().await;
    let causes = database.collection::<Document>("cause_fixture");
    let notices = database.collection::<Document>("notifications");
    let mut session = client.start_session().await.unwrap();
    let first = doc! {
        "_id": { "kind": "agent_approval_needed", "object": "agent-1", "cause": "approval-1" },
        "recipient": "recipient",
    };
    notices.insert_one(first.clone()).await.unwrap();

    session.start_transaction().await.unwrap();
    causes
        .insert_one(doc! { "_id": "approval-1" })
        .session(&mut session)
        .await
        .unwrap();
    write_approval_notice(&store, &mut session, "second", "approval-1")
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    assert_eq!(causes.count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(notices.count_documents(doc! {}).await.unwrap(), 1);
    assert_eq!(notices.find_one(doc! {}).await.unwrap(), Some(first));
    database.drop().await.unwrap();
}

#[async_trait]
impl cma_notifications::store::InboxAuthority for Authority {
    async fn standing(
        &self,
        subject: &SubjectId,
        session: &mut ClientSession,
    ) -> mongodb::error::Result<RecipientStanding> {
        self.fence(subject, session).await
    }

    async fn automatic_copy(
        &self,
        _: &SubjectId,
        kind: &str,
        object: &str,
        _: &mongodb::bson::Bson,
        _: &mut ClientSession,
    ) -> mongodb::error::Result<Option<(String, Option<NotificationLink>)>> {
        assert_eq!(kind, "agent_approval_needed");
        Ok(Some((
            format!("Agent {object} needs your approval."),
            Some(NotificationLink::Agent(cma_types::AgentId(
                object.to_owned(),
            ))),
        )))
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn inbox_scope_counts_read_and_withdrawal_in_the_recipient_snapshot() {
    use cma_notifications::{inbox::plan_inbox_subject, store::MongoInbox};

    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable MongoDB fixture URI");
    let client = Client::with_uri_str(uri).await.unwrap();
    let db = client.database(&format!(
        "notification_inbox_{}",
        uuid::Uuid::new_v4().simple()
    ));
    prepare_collection_indexes(&db).await;
    let order = cma_notifications::store::NotificationCommitOrder::new(&db);
    order.prepare().await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let authority = Arc::new(Authority {
        recipients: AtomicU64::new(2),
        last_broadcast_cutoff: AtomicI64::new(0),
        recipient_erasing: AtomicBool::new(false),
        recipient_fence_unavailable: AtomicBool::new(false),
        directory_unavailable: AtomicBool::new(false),
        sender_fences: AtomicU64::new(0),
    });
    let admin = Caller::new(
        SubjectId::new("admin"),
        Authorization::new([Capability::ConfigurePlatform]),
    );
    let commands = MongoNotifications::new(&db, authority.clone());
    let inbox = MongoInbox::new(&db, authority.clone(), &[3; 32]);
    let owner =
        plan_inbox_subject("recipient", "recipient", CredentialClass::PersonBrowser).unwrap();
    let other = plan_inbox_subject("second", "second", CredentialClass::Key).unwrap();
    let late = plan_inbox_subject("late", "late", CredentialClass::Key).unwrap();
    let direct = AdminMessage {
        target: AdminAudience::Direct("recipient".into()),
        text: "An update for you".into(),
        link: None,
    };
    let broadcast = AdminMessage {
        target: AdminAudience::Broadcast,
        text: "Maintenance tomorrow".into(),
        link: None,
    };
    let first = commands
        .preview_admin(&admin, direct.target.clone(), now)
        .await
        .unwrap();
    let first = commands
        .send_admin(&admin, "request-1", &first.id, &direct, now)
        .await
        .unwrap();
    order.index_batch().await.unwrap();
    let initial = inbox.list(owner, None, now * 1000).await.unwrap();
    assert_eq!(initial.unread_count, 1);
    assert_eq!(initial.items[0].id, first);
    assert!(!initial.items[0].read);
    assert!(inbox
        .open(other, &first, now * 1000)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        inbox.mark_read(other, &first, now * 1000).await.unwrap(),
        None
    );
    assert!(matches!(
        inbox
            .mark_all_read(other, initial.watermark.as_deref().unwrap())
            .await,
        Err(SendError::Invalid)
    ));
    assert!(matches!(
        inbox.list(other, Some("recipient:1"), now * 1000).await,
        Err(SendError::Invalid)
    ));

    let second = commands
        .preview_admin(&admin, broadcast.target.clone(), now)
        .await
        .unwrap();
    let second = commands
        .send_admin(&admin, "request-2", &second.id, &broadcast, now)
        .await
        .unwrap();
    assert_eq!(
        inbox
            .mark_all_read(owner, initial.watermark.as_deref().unwrap())
            .await
            .unwrap(),
        Some(())
    );
    order.index_batch().await.unwrap();
    let page = inbox.list(owner, None, now * 1000).await.unwrap();
    assert_eq!(page.unread_count, 1);
    assert_eq!(
        page.items
            .iter()
            .map(|item| (&item.id, item.read))
            .collect::<Vec<_>>(),
        vec![(&second, false), (&first, true)]
    );
    assert_eq!(
        inbox
            .list(other, None, now * 1000)
            .await
            .unwrap()
            .unread_count,
        1
    );
    assert_eq!(
        inbox
            .list(late, None, now * 1000)
            .await
            .unwrap()
            .unread_count,
        0
    );
    assert_eq!(
        inbox.mark_read(owner, &second, now * 1000).await.unwrap(),
        Some(())
    );
    assert_eq!(
        inbox
            .list(owner, None, now * 1000)
            .await
            .unwrap()
            .unread_count,
        0
    );
    assert_eq!(
        inbox
            .list(other, None, now * 1000)
            .await
            .unwrap()
            .unread_count,
        1
    );
    assert_eq!(
        commands
            .withdraw_admin(&admin, "request-withdraw", &second, now * 1000)
            .await
            .unwrap(),
        Some(second.clone())
    );
    assert!(inbox
        .open(other, &second, now * 1000)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        inbox
            .list(other, None, now * 1000)
            .await
            .unwrap()
            .unread_count,
        0
    );
    let mut sent = Vec::new();
    for index in 0..26 {
        let preview = commands
            .preview_admin(&admin, direct.target.clone(), now)
            .await
            .unwrap();
        let key = format!("page-request-{index}");
        sent.push(
            commands
                .send_admin(&admin, &key, &preview.id, &direct, now)
                .await
                .unwrap(),
        );
    }
    order.index_batch().await.unwrap();
    let page = inbox.list(owner, None, now * 1000).await.unwrap();
    assert_eq!(page.unread_count, 26);
    assert_eq!(
        page.items.iter().map(|entry| &entry.id).collect::<Vec<_>>(),
        sent[1..].iter().rev().collect::<Vec<_>>()
    );
    let next = page.next.as_deref().unwrap();
    let remainder = inbox.list(owner, Some(next), now * 1000).await.unwrap();
    assert_eq!(
        remainder
            .items
            .iter()
            .map(|entry| &entry.id)
            .collect::<Vec<_>>(),
        vec![&sent[0], &first]
    );
    assert_eq!(remainder.unread_count, 26);
    assert!(remainder.next.is_none());
    assert!(matches!(
        inbox.list(other, Some(next), now * 1000).await,
        Err(SendError::Invalid)
    ));
    authority.recipient_erasing.store(true, Ordering::SeqCst);
    assert!(matches!(
        inbox.list(owner, None, now * 1000).await,
        Err(SendError::Forbidden)
    ));
    db.drop().await.unwrap();
}

// Case (4): a new committed cause consumes one number, and a replay consumes none.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn automatic_cause_keeps_its_number_even_after_inbox_pruning() {
    let (client, database, store) = automatic_notice_fixture().await;
    let notices = database.collection::<Document>("notifications");
    let counters = database.collection::<Document>("notification_user_state");
    let counter_key = doc! { "_id": { "kind": "personal_allocator", "subject": "recipient" } };
    let first_key = doc! {
        "_id": { "kind": "agent_approval_needed", "object": "agent-1", "cause": "first" },
    };
    let second_key = doc! {
        "_id": { "kind": "agent_approval_needed", "object": "agent-1", "cause": "second" },
    };
    let mut session = client.start_session().await.unwrap();
    for request in ["first", "first"] {
        session.start_transaction().await.unwrap();
        write_approval_notice(&store, &mut session, "recipient", request)
            .await
            .unwrap();
        session.commit_transaction().await.unwrap();
    }
    assert_eq!(
        notices
            .find_one(first_key.clone())
            .await
            .unwrap()
            .unwrap()
            .get_i64("personal_number")
            .unwrap(),
        1
    );
    assert_eq!(
        counters
            .find_one(counter_key.clone())
            .await
            .unwrap()
            .unwrap()
            .get_i64("personal_number")
            .unwrap(),
        1
    );

    notices.delete_one(first_key.clone()).await.unwrap();
    session.start_transaction().await.unwrap();
    write_approval_notice(&store, &mut session, "recipient", "first")
        .await
        .unwrap();
    write_approval_notice(&store, &mut session, "recipient", "second")
        .await
        .unwrap();
    write_approval_notice(&store, &mut session, "second", "other")
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();

    assert!(notices.find_one(first_key).await.unwrap().is_none());
    assert_eq!(
        notices
            .find_one(second_key)
            .await
            .unwrap()
            .unwrap()
            .get_i64("personal_number")
            .unwrap(),
        2
    );
    assert_eq!(
        counters
            .find_one(counter_key)
            .await
            .unwrap()
            .unwrap()
            .get_i64("personal_number")
            .unwrap(),
        2
    );
    assert_eq!(
        counters
            .find_one(doc! { "_id": { "kind": "personal_allocator", "subject": "second" } })
            .await
            .unwrap()
            .unwrap()
            .get_i64("personal_number")
            .unwrap(),
        1
    );
    database.drop().await.unwrap();
}

async fn automatic_read_fixture() -> (
    Client,
    Database,
    AutomaticNotifications,
    cma_notifications::store::MongoInbox,
) {
    let (client, database, automatic) = automatic_notice_fixture().await;
    let authority = Arc::new(Authority {
        recipients: AtomicU64::new(2),
        last_broadcast_cutoff: AtomicI64::new(0),
        recipient_erasing: AtomicBool::new(false),
        recipient_fence_unavailable: AtomicBool::new(false),
        directory_unavailable: AtomicBool::new(false),
        sender_fences: AtomicU64::new(0),
    });
    let inbox = cma_notifications::store::MongoInbox::new(&database, authority, &[3; 32]);
    (client, database, automatic, inbox)
}

// Case (3): advancing administrator 10 must never discard the sparse personal 4 mark.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn read_all_prunes_sparse_marks_only_in_their_respective_streams() {
    use cma_notifications::inbox::plan_inbox_subject;

    let (client, database, automatic, inbox) = automatic_read_fixture().await;
    let notices = database.collection::<Document>("notifications");
    let order = cma_notifications::store::NotificationCommitOrder::new(&database);
    order.prepare().await.unwrap();
    notices
        .insert_one(doc! { "_id": "inbox_sequence", "position": 10_i64 })
        .await
        .unwrap();
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    for request in ["first", "second", "third"] {
        write_approval_notice(&automatic, &mut session, "recipient", request)
            .await
            .unwrap();
    }
    session.commit_transaction().await.unwrap();
    let owner =
        plan_inbox_subject("recipient", "recipient", CredentialClass::PersonBrowser).unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    order.index_batch().await.unwrap();
    let page = inbox.list(owner, None, now).await.unwrap();

    session.start_transaction().await.unwrap();
    write_approval_notice(&automatic, &mut session, "recipient", "fourth")
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    let state = database.collection::<Document>("notification_user_state");
    let mark = |id: &str| doc! { "_id": { "subject": "recipient", "item": id }, "subject": "recipient", "item": id };
    let mut admin = mark("admin-10");
    admin.insert("position", 10_i64);
    let mut personal_before = mark("personal-3");
    personal_before.insert("personal_number", 3_i64);
    let mut personal_after = mark("personal-4");
    personal_after.insert("personal_number", 4_i64);
    let mut other = doc! { "_id": { "subject": "second", "item": "other" }, "subject": "second", "item": "other" };
    other.insert("personal_number", 3_i64);
    state
        .insert_many([
            admin,
            personal_before,
            personal_after.clone(),
            other.clone(),
        ])
        .await
        .unwrap();

    // MongoDB 8.0 src/mongo/base/error_codes.yml names codes 2 and 112.
    const BAD_VALUE: i32 = 2;
    const WRITE_CONFLICT: i32 = 112;
    let controls = client.database("admin");
    let watermark = page.watermark.as_deref().unwrap();
    controls
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": { "times": 1_i32 },
            "data": { "failCommands": ["delete"], "errorCode": BAD_VALUE },
        })
        .await
        .unwrap();
    assert_eq!(
        inbox.mark_all_read(owner, watermark).await,
        Err(SendError::Unavailable)
    );
    assert!(state
        .find_one(doc! { "_id": { "subject": "recipient" } })
        .await
        .unwrap()
        .is_none());
    assert!(state.find_one(mark("admin-10")).await.unwrap().is_some());
    assert!(state.find_one(mark("personal-3")).await.unwrap().is_some());

    controls
        .run_command(doc! {
            "configureFailPoint": "failCommand", "mode": { "times": 1_i32 },
            "data": { "failCommands": ["delete"], "errorCode": WRITE_CONFLICT,
                "errorLabels": [TRANSIENT_TRANSACTION_ERROR] },
        })
        .await
        .unwrap();
    assert_eq!(
        inbox
            .mark_all_read(owner, page.watermark.as_deref().unwrap())
            .await
            .unwrap(),
        Some(())
    );
    assert_eq!(
        state
            .find_one(doc! { "_id": { "subject": "recipient" } })
            .await
            .unwrap(),
        Some(
            doc! { "_id": { "subject": "recipient" }, "subject": "recipient", "read_through": 10_i64, "personal_read_through": 3_i64 }
        )
    );
    assert!(state.find_one(mark("admin-10")).await.unwrap().is_none());
    assert!(state.find_one(mark("personal-3")).await.unwrap().is_none());
    assert_eq!(
        state.find_one(mark("personal-4")).await.unwrap(),
        Some(personal_after)
    );
    assert_eq!(state.find_one(other.clone()).await.unwrap(), Some(other));
    database.drop().await.unwrap();
}

// Case (1): even a later continuation carries the original pair.
#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn automatic_arrival_after_page_remains_unread() {
    use cma_notifications::inbox::plan_inbox_subject;

    let (client, database, automatic, inbox) = automatic_read_fixture().await;
    let notices = database.collection::<Document>("notifications");
    let state = database.collection::<Document>("notification_user_state");
    let order = cma_notifications::store::NotificationCommitOrder::new(&database);
    order.prepare().await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let mut rows = vec![doc! { "_id": "inbox_sequence", "position": 26_i64 }];
    for position in 1_i64..=26 {
        rows.push(doc! { "_id": format!("admin-{position}"), "position": position, "sender": "admin",
            "audience": { "kind": "direct", "value": "recipient" }, "text": "Test notice",
            "created_at": DateTime::from_millis(now), "expires_at": DateTime::from_millis(now + 60_000),
            "withdrawn": false });
    }
    notices.insert_many(rows).await.unwrap();
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    for request in ["first", "second", "third"] {
        write_approval_notice(&automatic, &mut session, "recipient", request)
            .await
            .unwrap();
    }
    session.commit_transaction().await.unwrap();

    let owner = plan_inbox_subject("recipient", "recipient", CredentialClass::Key).unwrap();
    order.index_batch().await.unwrap();
    let first = inbox.list(owner, None, now).await.unwrap();
    let cursor = first.next.as_deref().unwrap();
    let watermark = first.watermark.as_deref().unwrap();
    let mut tampered = cursor.as_bytes().to_vec();
    tampered[0] = if tampered[0] == b'A' { b'B' } else { b'A' };
    assert!(matches!(
        inbox
            .list(owner, Some(std::str::from_utf8(&tampered).unwrap()), now)
            .await,
        Err(SendError::Invalid)
    ));

    session.start_transaction().await.unwrap();
    write_approval_notice(&automatic, &mut session, "recipient", "fourth")
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    order.index_batch().await.unwrap();
    let second = inbox.list(owner, Some(cursor), now).await.unwrap();
    assert_eq!(second.watermark.as_deref(), Some(watermark));
    assert_eq!(
        inbox
            .mark_all_read(owner, second.watermark.as_deref().unwrap())
            .await
            .unwrap(),
        Some(())
    );
    let retained = state
        .find_one(doc! { "_id": { "subject": "recipient" } })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.get_i64("read_through").unwrap(), 26);
    assert_eq!(retained.get_i64("personal_read_through").unwrap(), 3);
    assert_eq!(second.unread_count, 29);
    assert_eq!(inbox.list(owner, None, now).await.unwrap().unread_count, 1);
    assert!(matches!(
        inbox.list(owner, Some(&"x".repeat(4097)), now).await,
        Err(SendError::Invalid)
    ));
    assert!(matches!(
        inbox
            .open(owner, &format!("automatic.{}", "x".repeat(2049)), now)
            .await,
        Err(SendError::Invalid)
    ));
    let current = inbox.list(owner, None, now).await.unwrap();
    assert!(!current.items[0].read);
    assert_eq!(current.items[0].text, "Agent agent-1 needs your approval.");
    let later_id = current.items[0].id.clone();
    assert!(
        !inbox
            .open(owner, &later_id, now)
            .await
            .unwrap()
            .unwrap()
            .read
    );
    assert_eq!(
        inbox.mark_read(owner, &later_id, now).await.unwrap(),
        Some(())
    );
    assert!(
        inbox
            .open(owner, &later_id, now)
            .await
            .unwrap()
            .unwrap()
            .read
    );
    assert_eq!(inbox.list(owner, None, now).await.unwrap().unread_count, 0);
    let later = notices
        .find_one(doc! { "_id": {
            "kind": "agent_approval_needed", "object": "agent-1", "cause": "fourth"
        }})
        .await
        .unwrap()
        .unwrap();
    assert_eq!(later.get_i64("personal_number").unwrap(), 4);

    let latest = inbox.list(owner, None, now).await.unwrap();
    assert_eq!(
        inbox
            .mark_all_read(owner, latest.watermark.as_deref().unwrap())
            .await
            .unwrap(),
        Some(())
    );
    assert_eq!(
        inbox.mark_all_read(owner, watermark).await.unwrap(),
        Some(())
    );
    let retained = state
        .find_one(doc! { "_id": { "subject": "recipient" } })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.get_i64("personal_read_through").unwrap(), 4);
    database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn notification_order_uses_mongo_commit_time_across_transactions() {
    use cma_notifications::{inbox::plan_inbox_subject, store::NotificationCommitOrder};
    use mongodb::bson::Timestamp;

    let (client, database, _, inbox) = automatic_read_fixture().await;
    let notices = database.collection::<Document>("notifications");
    let order = NotificationCommitOrder::new(&database);
    let untracked = doc! { "_id": "before-checkpoint", "recipient": "recipient" };
    notices.insert_one(untracked.clone()).await.unwrap();
    assert!(order.prepare().await.is_err());
    notices.delete_one(untracked).await.unwrap();
    order.prepare().await.unwrap();
    order.prepare().await.unwrap();
    order.index_batch().await.unwrap();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let item = |id: &str, position: i64, requested_at: i64| {
        doc! {
            "_id": id, "position": position, "sender": "admin",
            "audience": { "kind": "direct", "value": "recipient" },
            "text": id, "created_at": DateTime::from_millis(requested_at),
            "expires_at": DateTime::from_millis(now + 60_000), "withdrawn": false,
        }
    };

    let mut starts_first = client.start_session().await.unwrap();
    let mut starts_later = client.start_session().await.unwrap();
    starts_first.start_transaction().await.unwrap();
    notices
        .insert_one(item("commit-later", 27, now - 2_000))
        .session(&mut starts_first)
        .await
        .unwrap();
    starts_later.start_transaction().await.unwrap();
    let tied = (0_i64..=25)
        .map(|index| item(&format!("id{index:02}"), index + 1, now - 1_000))
        .collect::<Vec<_>>();
    notices
        .insert_many(tied)
        .session(&mut starts_later)
        .await
        .unwrap();
    starts_later.commit_transaction().await.unwrap();
    starts_first.commit_transaction().await.unwrap();

    let stamp = |row: &Document| -> Timestamp { row.get_timestamp("commit_order").unwrap() };
    order.index_batch().await.unwrap();
    let later = notice_by_id(&notices, "commit-later").await;
    let first = notice_by_id(&notices, "id25").await;
    let last = notice_by_id(&notices, "id00").await;
    assert_eq!(later.get_str("inbox_id").unwrap(), "commit-later");
    assert!(stamp(&later) > stamp(&first));
    assert_eq!(stamp(&first), stamp(&last));

    notices
        .insert_one(doc! { "_id": "inbox_sequence", "position": 26_i64 })
        .await
        .unwrap();
    let owner = plan_inbox_subject("recipient", "recipient", CredentialClass::Key).unwrap();
    let page = inbox.list(owner, None, now).await.unwrap();
    let ids: Vec<_> = page.items.iter().map(|entry| entry.id.as_str()).collect();
    let tied_ids = (1..=25)
        .rev()
        .map(|id| format!("id{id:02}"))
        .collect::<Vec<_>>();
    assert_eq!(ids, tied_ids);
    let next = inbox.list(owner, page.next.as_deref(), now).await.unwrap();
    assert_eq!(next.items.len(), 1);
    assert_eq!(next.items[0].id, "id00");
    assert_eq!(next.watermark, page.watermark);
    assert!(next.next.is_none());
    assert_eq!(next.unread_count, 26);

    notices
        .update_one(
            doc! { "_id": "inbox_sequence" },
            doc! { "$set": { "position": 27_i64 } },
        )
        .await
        .unwrap();
    let merged = inbox.list(owner, None, now).await.unwrap();
    let ordered = merged
        .items
        .iter()
        .take(3)
        .map(|entry| entry.id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(ordered, ["commit-later", "id25", "id24"]);
    database.drop().await.unwrap();
}

async fn notice_by_id(collection: &mongodb::Collection<Document>, id: &str) -> Document {
    collection
        .find_one(doc! { "_id": id })
        .await
        .unwrap()
        .unwrap()
}
