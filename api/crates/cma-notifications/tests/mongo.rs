use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use cma_notifications::{
    rules::Audience,
    service::{AdminAudience, AdminMessage, SendError},
    store::{notification_indexes, AdminAuthority, MongoNotifications},
};
use cma_types::{Authorization, Caller, Capability, SubjectId};
use mongodb::{
    bson::{doc, Document},
    Client, ClientSession,
};

struct Authority {
    recipients: AtomicU64,
    recipient_erasing: AtomicBool,
}

#[async_trait]
impl AdminAuthority for Authority {
    async fn fence(
        &self,
        subject: &SubjectId,
        _: &mut ClientSession,
    ) -> mongodb::error::Result<bool> {
        Ok(subject.as_str() != "recipient" || !self.recipient_erasing.load(Ordering::SeqCst))
    }

    async fn count(
        &self,
        audience: Audience<'_>,
        _: &mut ClientSession,
    ) -> mongodb::error::Result<u64> {
        Ok(match audience {
            Audience::Direct("recipient") => 1,
            Audience::Direct(_) => 0,
            Audience::Broadcast(_) => self.recipients.load(Ordering::SeqCst),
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
    for (collection, indexes) in notification_indexes() {
        database
            .collection::<Document>(collection)
            .create_indexes(indexes)
            .await
            .unwrap();
    }
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    )
    .unwrap();
    let authority = Arc::new(Authority {
        recipients: AtomicU64::new(8),
        recipient_erasing: AtomicBool::new(false),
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
    assert_eq!(
        commands
            .find_one(doc! { "_id": { "kind": "preview", "actor": "admin" } })
            .await
            .unwrap()
            .unwrap()
            .get_str("id")
            .unwrap(),
        preview.id,
    );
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
    let preview = store
        .preview_admin(&admin, message.target.clone(), now)
        .await
        .unwrap();
    let left = store.send_admin(&admin, "message", &preview.id, &message, now);
    let right = store.send_admin(&admin, "message", &preview.id, &message, now);
    let (left, right) = tokio::join!(left, right);
    let id = left.unwrap();
    assert_eq!(right, Ok(id.clone()));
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
            .send_admin(&admin, "message", "missing", &message, now)
            .await,
        Ok(id)
    );
    let changed = AdminMessage {
        text: "Different message".into(),
        ..message
    };
    assert_eq!(
        store
            .send_admin(&admin, "message", "missing", &changed, now)
            .await,
        Err(SendError::Conflict)
    );

    let direct = AdminMessage {
        target: AdminAudience::Direct("recipient".into()),
        text: "Maintenance".into(),
        link: None,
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
    assert_eq!(
        store
            .send_admin(&admin, "direct", "missing", &direct, now)
            .await,
        Ok(direct_id)
    );
    database.drop().await.unwrap();
}
