//! Reads of the settings singleton and its conflict revision.

use mongodb::{
    bson::{doc, Document},
    Collection,
};

use crate::platform_service::StoredPlatformSettings;
use crate::rules::settings_readback_revision;
use crate::settings_defaults::InitialSettings;
use crate::StoreError;

use super::{from_doc, read_settings, SettingsDoc, SETTINGS_ID};

// formal: core — Read the BSON singleton with MongoDB and pass a missing row to initial settings. | rules::initial_visitor_cap
pub async fn read_snapshot(
    settings: &Collection<SettingsDoc>,
    initial: InitialSettings,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<StoredPlatformSettings, StoreError> {
    let document = settings
        .clone_with_type::<Document>()
        .find_one(doc! { "_id": SETTINGS_ID })
        .await
        .map_err(|error| StoreError::Unavailable(format!("read platform settings: {error}")))?;
    decode_snapshot(document, initial, require_current)
}

// formal: core — Read the typed MongoDB row for the verified revision projection. | rules::settings_readback_revision
pub async fn read_revision(
    settings: &Collection<SettingsDoc>,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<u64, StoreError> {
    let document = settings
        .find_one(doc! { "_id": SETTINGS_ID })
        .await
        .map_err(|error| {
            StoreError::Unavailable(format!("read platform settings revision: {error}"))
        })?;
    decode_revision(document, require_current)
}

// formal: core — Decode and validate a retained BSON Document or construct the initial settings for an absent row. | rules::initial_visitor_cap
pub fn decode_snapshot(
    document: Option<Document>,
    initial: InitialSettings,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<StoredPlatformSettings, StoreError> {
    match document {
        Some(document) => read_settings(document, require_current),
        None => Ok(StoredPlatformSettings {
            revision: settings_readback_revision(None),
            changes: Default::default(),
            settings: initial.platform(),
        }),
    }
}

// formal: core — Decode the typed row under the caller's schema validator and project its revision. | rules::settings_readback_revision
pub fn decode_revision(
    document: Option<SettingsDoc>,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<u64, StoreError> {
    let stored = document
        .map(|document| from_doc(document, require_current))
        .transpose()?;
    let revision = stored.map(|stored| stored.revision);
    Ok(settings_readback_revision(revision))
}
