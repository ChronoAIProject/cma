use cma_platform::platform::PlatformSettings;
use cma_platform::settings_defaults::InitialSettings;
use cma_platform::settings_storage::read::{decode_revision, decode_snapshot};
use cma_platform::settings_storage::SettingsDoc;
use cma_types::StoreError;
use mongodb::bson::serialize_to_document;

fn check_schema(version: i64) -> Result<(), StoreError> {
    if version == 4 {
        Ok(())
    } else {
        Err(StoreError::Malformed("settings fixture schema".into()))
    }
}

#[test]
fn settings_reads_preserve_absence_validation_and_revision_readback() {
    let initial = InitialSettings::new(true);
    let absent = decode_snapshot(None, initial, |_| {
        Err(StoreError::Malformed("schema check on absent row".into()))
    })
    .unwrap();
    assert_eq!(absent.revision, 0);
    assert_eq!(absent.settings.limits.visitor_max_sandboxes, 2);
    assert!(absent.changes.is_empty());
    assert_eq!(decode_revision(None, check_schema), Ok(0));

    let mut current = SettingsDoc {
        id: "platform".into(),
        document_schema_version: 4,
        settings: PlatformSettings::default(),
        concurrency: Default::default(),
        agent_open_concurrency: Some(3),
        revision: 5,
        setting_changes: None,
    };
    current.settings.limits.visitor_max_sandboxes = 6;
    let raw = serialize_to_document(&current).unwrap();
    let stored = decode_snapshot(Some(raw), initial, check_schema).unwrap();
    assert_eq!(stored.revision, 5);
    assert_eq!(stored.settings.limits.visitor_max_sandboxes, 6);
    assert_eq!(stored.settings.concurrency.agent_open_concurrency, Some(3));

    current.concurrency.ordinary_relay_requests = Some(0);
    let raw = serialize_to_document(&current).unwrap();
    assert_eq!(
        decode_snapshot(Some(raw), initial, check_schema),
        Err(StoreError::Malformed(
            "invalid request: concurrency.ordinary_relay_requests must be between 1 and 4096"
                .into()
        ))
    );
    assert_eq!(decode_revision(Some(current.clone()), check_schema), Ok(5));

    current.document_schema_version = 3;
    let raw = serialize_to_document(&current).unwrap();
    let refused = StoreError::Malformed("settings fixture schema".into());
    assert_eq!(
        decode_snapshot(Some(raw), initial, check_schema),
        Err(refused.clone()),
    );
    assert_eq!(
        decode_revision(Some(current.clone()), check_schema),
        Err(refused),
    );

    current.document_schema_version = 4;
    current.revision = -1;
    assert_eq!(
        decode_revision(Some(current.clone()), check_schema),
        Err(StoreError::Malformed(
            "platform settings revision must not be negative".into()
        ))
    );

    current.revision = 9_223_372_036_854_775_807;
    assert_eq!(
        decode_revision(Some(current), check_schema),
        Ok(9_223_372_036_854_775_807)
    );
}
