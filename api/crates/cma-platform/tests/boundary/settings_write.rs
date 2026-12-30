use cma_platform::platform::PlatformSettings;
use cma_platform::platform_service::{PlatformSettingChange, PlatformSettingChanges};
use cma_platform::settings_storage::write::prepare_settings_write;
use cma_types::{StoreError, SubjectId};
use mongodb::bson::doc;

#[test]
fn settings_write_pins_revision_filter_upsert_and_attribution() {
    let mut settings = PlatformSettings::default();
    settings.concurrency.ordinary_relay_requests = Some(7);
    settings.concurrency.file_preview_concurrency = Some(5);
    settings.concurrency.agent_open_concurrency = Some(3);
    let entries = PlatformSettingChanges::from([(
        "agent_open_concurrency".into(),
        PlatformSettingChange {
            actor: SubjectId::new("operator-test"),
            at: "2026-01-02T03:04:05Z".into(),
            revision: 5,
        },
    )]);

    let bootstrap = prepare_settings_write(4, 0, &settings, None).unwrap();
    assert_eq!(
        bootstrap.filter,
        doc! { "_id": "platform", "document_schema_version": 4_i64, "revision": 0_i64 }
    );
    assert!(bootstrap.upsert);
    let bootstrap_set = bootstrap.pipeline[0].get_document("$set").unwrap();
    assert!(!bootstrap_set.contains_key("setting_changes"));

    let update = prepare_settings_write(4, 4, &settings, Some(&entries)).unwrap();
    assert_eq!(
        update.filter,
        doc! { "_id": "platform", "document_schema_version": 4_i64, "revision": 4_i64 }
    );
    assert!(!update.upsert);
    assert_eq!(update.pipeline.len(), 1);
    let set = update.pipeline[0].get_document("$set").unwrap();
    assert_eq!(set.get_i64("document_schema_version").unwrap(), 4);
    assert_eq!(
        set.get_document("revision").unwrap(),
        &doc! { "$add": [{ "$ifNull": ["$revision", 0_i64] }, 1_i64] }
    );
    assert_eq!(
        set.get_document("concurrency").unwrap(),
        &doc! { "$literal": {
            "ordinary_relay_requests": 7_i32,
            "file_preview_concurrency": 5_i32,
        } }
    );
    assert_eq!(
        set.get_document("agent_open_concurrency").unwrap(),
        &doc! { "$literal": 3_i32 }
    );
    assert_eq!(
        set.get_document("setting_changes").unwrap(),
        &doc! { "$literal": {
            "coverage_revision": 5_i64,
            "entries": {
                "agent_open_concurrency": {
                    "actor": "operator-test",
                    "at": "2026-01-02T03:04:05Z",
                    "revision": 5_i64,
                },
            },
        } }
    );
    assert!(!set.contains_key("admission_policy_fence"));
    assert!(!set
        .get_document("settings")
        .unwrap()
        .get_document("$literal")
        .unwrap()
        .contains_key("concurrency"));

    let last_coverage =
        prepare_settings_write(4, 9_223_372_036_854_775_806, &settings, Some(&entries)).unwrap();
    assert_eq!(
        last_coverage.pipeline[0]
            .get_document("$set")
            .unwrap()
            .get_document("setting_changes")
            .unwrap()
            .get_document("$literal")
            .unwrap()
            .get_i64("coverage_revision")
            .unwrap(),
        9_223_372_036_854_775_807
    );
    let last = prepare_settings_write(4, 9_223_372_036_854_775_807, &settings, None).unwrap();
    assert_eq!(
        last.filter.get_i64("revision").unwrap(),
        9_223_372_036_854_775_807
    );
    assert!(!last.upsert);
    assert!(matches!(
        prepare_settings_write(4, 9_223_372_036_854_775_807, &settings, Some(&entries)),
        Err(StoreError::Malformed(message)) if message.starts_with("platform setting changes: ")
    ));
    assert!(matches!(
        prepare_settings_write(4, 9_223_372_036_854_775_808, &settings, Some(&entries)),
        Err(StoreError::RevisionConflict {
            expected: 9_223_372_036_854_775_808,
            actual: 0,
        })
    ));
}
