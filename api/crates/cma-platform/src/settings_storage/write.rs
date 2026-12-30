//! Compare-and-set inputs for the singleton settings row.

use mongodb::bson::{doc, Document};

use super::{update_pipeline, PlatformSettingChanges, PlatformSettings, StoreError, SETTINGS_ID};
use crate::rules::settings_write_revision;

pub struct SettingsWrite {
    pub filter: Document,
    pub pipeline: Vec<Document>,
    pub upsert: bool,
}

// formal: core — Render the verified guard and attribution plan into BSON and map overflow to RevisionConflict. | rules::settings_write_revision
pub fn prepare_settings_write(
    schema_version: i64,
    expected_revision: u64,
    settings: &PlatformSettings,
    changes: Option<&PlatformSettingChanges>,
) -> Result<SettingsWrite, StoreError> {
    let revision = settings_write_revision(expected_revision, changes.is_some()).ok_or(
        StoreError::RevisionConflict {
            expected: expected_revision,
            actual: 0,
        },
    )?;
    Ok(SettingsWrite {
        filter: doc! {
            "_id": SETTINGS_ID,
            "document_schema_version": schema_version,
            "revision": revision.expected,
        },
        pipeline: update_pipeline(
            schema_version,
            settings,
            revision.attribution_revision.zip(changes),
        )?,
        upsert: revision.upsert,
    })
}
