//! Compare-and-set inputs for the singleton settings row.

use mongodb::bson::{doc, Document};

use cma_platform::settings_storage::update_pipeline;

use super::{PlatformSettingChanges, PlatformSettings, StoreError, SETTINGS_ID};

pub struct SettingsWrite {
    pub filter: Document,
    pub pipeline: Vec<Document>,
    pub upsert: bool,
}

pub fn prepare_settings_write(
    schema_version: i64,
    expected_revision: u64,
    settings: &PlatformSettings,
    changes: Option<&PlatformSettingChanges>,
) -> Result<SettingsWrite, StoreError> {
    let expected = i64::try_from(expected_revision).map_err(|_| StoreError::RevisionConflict {
        expected: expected_revision,
        actual: 0,
    })?;
    Ok(SettingsWrite {
        filter: doc! {
            "_id": SETTINGS_ID,
            "document_schema_version": schema_version,
            "revision": expected,
        },
        pipeline: update_pipeline(
            schema_version,
            settings,
            changes.map(|entries| (expected_revision + 1, entries)),
        )?,
        upsert: expected_revision == 0,
    })
}
