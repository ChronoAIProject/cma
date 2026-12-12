use super::*;
use crate::store::activity::{MongoActivityStore, ACTIVITY};
use layer2_core::{
    ActivityService, Authorization, Caller, Capability, CoreError, PlatformSettingsService,
    SubjectId,
};
use mongodb::options::ClientOptions;
use std::{sync::Arc, time::Duration};

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_FAILPOINT_URI pointing at a disposable replica set"]
async fn rejected_configure_audit_rolls_back_settings_and_revision() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_FAILPOINT_URI").unwrap();
    let admin = Client::with_uri_str(&uri).await.unwrap();
    let name = format!("settings_atomic_{}", uuid::Uuid::new_v4().simple());
    let mut options = ClientOptions::parse(&uri).await.unwrap();
    options.app_name = Some(name.clone());
    let client = Client::with_options(options).unwrap();
    let database = client.database(&name);
    let store = Arc::new(
        MongoPlatformSettingsStore::open(&client, &name)
            .await
            .unwrap(),
    );
    let activity = MongoActivityStore::open(&client, &name, Duration::from_secs(86400))
        .await
        .unwrap();
    let service =
        PlatformSettingsService::new(store.clone(), ActivityService::new(Arc::new(activity)));
    let caller = Caller::new(
        SubjectId::new("operator"),
        Authorization::new([Capability::ConfigurePlatform]),
    );

    let mut policy = PlatformSettings::default();
    policy.triggers.orchestration_paused = false;
    let current = service
        .configure_platform(&caller, 0, &policy)
        .await
        .unwrap();
    let rows = database.collection::<Document>(SETTINGS);
    let before = rows
        .find_one(doc! {"_id": SETTINGS_ID})
        .await
        .unwrap()
        .unwrap();
    let activity = database.collection::<Document>(ACTIVITY);
    let mut updated = current.settings.clone();
    updated.retention.agent_log_days += 1;
    for trigger in [false, true] {
        admin
            .database("admin")
            .run_command(doc! {
                "configureFailPoint": "failCommand", "mode": {"times": 1},
                "data": {"failCommands": ["insert"], "errorCode": 121, "appName": &name},
            })
            .await
            .unwrap();
        let result = if trigger {
            service.pause_triggers(&caller).await
        } else {
            service
                .configure_platform(&caller, current.revision, &updated)
                .await
        };
        assert!(matches!(result, Err(CoreError::RuntimeUnavailable(_))));
        assert_eq!(
            rows.find_one(doc! {"_id": SETTINGS_ID})
                .await
                .unwrap()
                .unwrap(),
            before,
            "a refused Configure audit must leave policy, revision and field attribution unchanged"
        );
        assert_eq!(activity.count_documents(doc! {}).await.unwrap(), 1);
    }
    let committed = service
        .configure_platform(&caller, current.revision, &updated)
        .await
        .unwrap();
    assert_eq!(committed.revision, current.revision + 1);
    assert_eq!(activity.count_documents(doc! {}).await.unwrap(), 2);
    database.drop().await.unwrap();
}

#[test]
fn settings_reader_accepts_additive_members_and_rejects_an_invalid_container() {
    let mut row = doc! {
        "_id": SETTINGS_ID, "revision": 3_i64, "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "settings": mongodb::bson::serialize_to_document(&PlatformSettings::default()).unwrap()
    };
    let predecessor = read_settings(row.clone()).unwrap();
    row.insert("operator_settings", doc! {"future_group": {"slots": 0}});
    assert_eq!(read_settings(row.clone()).unwrap(), predecessor);
    row.insert("operator_settings", false);
    assert!(
        matches!(read_settings(row), Err(StoreError::Malformed(_))),
        "an invalid extension container must be refused before policy can be changed"
    );
}
