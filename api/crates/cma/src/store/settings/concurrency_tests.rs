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
    settings.concurrency.agent_open_concurrency = Some(9);
    let updated = update_pipeline(&settings, None).unwrap();
    let set = updated[0].get_document("$set").unwrap();
    let concurrency = set
        .get_document("concurrency")
        .unwrap()
        .get_document("$literal")
        .unwrap();
    // The previous AM rejects any new member in this strict subdocument.
    assert_eq!(row.get_document("concurrency").unwrap(), concurrency);
    row.insert(
        "agent_open_concurrency",
        set.get_document("agent_open_concurrency")
            .unwrap()
            .get("$literal")
            .unwrap()
            .clone(),
    );
    assert_eq!(read_settings(row.clone()).unwrap().settings, settings);
    // A previous AM updates the two known limits in place and leaves siblings intact.
    row.insert(
        "concurrency",
        doc! { "ordinary_relay_requests": 7, "file_preview_concurrency": null },
    );
    settings.concurrency.ordinary_relay_requests = Some(7);
    assert_eq!(read_settings(row.clone()).unwrap().settings, settings);
    row.insert("agent_open_concurrency", 42);
    assert!(matches!(
        read_settings(row.clone()),
        Err(StoreError::Malformed(_))
    ));
    row.remove("agent_open_concurrency");
    row.insert("concurrency", doc! { "ordinary_relay_requests": 4097 });
    assert!(matches!(read_settings(row), Err(StoreError::Malformed(_))));
}
