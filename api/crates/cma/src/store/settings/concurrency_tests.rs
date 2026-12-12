use super::*;

#[test]
fn concurrency_and_legacy_settings_share_one_revision_without_changing_the_old_payload() {
    let mut settings = PlatformSettings::default();
    settings.concurrency.ordinary_relay_requests = Some(3);
    let pipeline = update_pipeline(&settings, None).unwrap();
    let set = pipeline[0].get_document("$set").unwrap();
    let inner = set
        .get_document("settings")
        .unwrap()
        .get_document("$literal")
        .unwrap();
    assert_eq!(
        inner,
        &mongodb::bson::serialize_to_document(&PlatformSettings::default()).unwrap()
    );
    let mut row = doc! {
        "_id": SETTINGS_ID, "document_schema_version": DOCUMENT_SCHEMA_VERSION, "revision": 1_i64,
        "settings": inner.clone(),
    };
    assert_eq!(
        read_settings(row.clone()).unwrap().settings.concurrency,
        Default::default()
    );
    row.insert(
        "concurrency",
        set.get_document("concurrency")
            .unwrap()
            .get_document("$literal")
            .unwrap()
            .clone(),
    );
    assert_eq!(read_settings(row.clone()).unwrap().settings, settings);
    row.insert("concurrency", doc! { "ordinary_relay_requests": 4097 });
    assert!(matches!(read_settings(row), Err(StoreError::Malformed(_))));
}

#[tokio::test]
async fn unrelated_settings_revisions_advance_without_waking_admission() {
    let client = Client::with_options(mongodb::options::ClientOptions::default()).unwrap();
    let store =
        MongoPlatformSettingsStore::handles(&client.database("settings_test"), Default::default());
    let mut receiver = store.concurrency();
    let mut current = StoredPlatformSettings {
        settings: PlatformSettings::default(),
        revision: 1,
        changes: Default::default(),
    };
    current.settings.concurrency.ordinary_relay_requests = Some(1);
    store.observe(&current);
    receiver.borrow_and_update();
    current.revision = 2;
    store.observe(&current);
    assert!(
        !receiver.has_changed().unwrap(),
        "an unrelated settings write must not restart preview admission"
    );
    assert_eq!(receiver.borrow().0, 2);
    current.revision = 1;
    current.settings.concurrency.ordinary_relay_requests = Some(2);
    store.observe(&current);
    assert_eq!(receiver.borrow().1.ordinary_relay_requests, Some(1));
}
