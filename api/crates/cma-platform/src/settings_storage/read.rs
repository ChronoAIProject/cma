//! Reads of the settings singleton and its conflict revision.

use mongodb::{
    bson::{doc, Document},
    Collection,
};

use crate::platform_service::StoredPlatformSettings;
use crate::settings_defaults::InitialSettings;
use crate::StoreError;

use super::{from_doc, read_settings, SettingsDoc, SETTINGS_ID};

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

pub fn decode_snapshot(
    document: Option<Document>,
    initial: InitialSettings,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<StoredPlatformSettings, StoreError> {
    match document {
        Some(document) => read_settings(document, require_current),
        None => Ok(StoredPlatformSettings {
            revision: 0,
            changes: Default::default(),
            settings: initial.platform(),
        }),
    }
}

pub fn decode_revision(
    document: Option<SettingsDoc>,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<u64, StoreError> {
    let stored = document
        .map(|document| from_doc(document, require_current))
        .transpose()?;
    Ok(stored.map_or(0, |stored| stored.revision))
}
