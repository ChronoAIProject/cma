//! BSON format for the platform settings singleton.

pub mod admission;
pub mod barrier;
pub mod concurrency;
pub mod inactivity_fence;
pub mod mongo;
pub mod read;
pub mod write;

use mongodb::bson::{doc, Bson, Document};
use serde::{Deserialize, Serialize};

use crate::platform::{ConcurrencySettings, PlatformSettings};
use crate::platform_service::{PlatformSettingChanges, StoredPlatformSettings};
use crate::StoreError;

pub const SETTINGS_ID: &str = "platform";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsDoc {
    #[serde(rename = "_id")]
    pub id: String,
    pub document_schema_version: i64,
    pub settings: PlatformSettings,
    #[serde(default)]
    pub concurrency: ConcurrencySettings,
    #[serde(default)]
    pub agent_open_concurrency: Option<u16>,
    pub revision: i64,
    #[serde(default)]
    pub setting_changes: Option<Bson>,
}

#[derive(Serialize, Deserialize)]
/// Metadata is usable only for the document revision that wrote it.
pub struct SettingChanges {
    pub coverage_revision: u64,
    pub entries: PlatformSettingChanges,
}

pub fn read_settings(
    document: Document,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<StoredPlatformSettings, StoreError> {
    let document = mongodb::bson::deserialize_from_document(document)
        .map_err(|error| StoreError::Malformed(format!("platform settings: {error}")))?;
    let stored = from_doc(document, require_current)?;
    stored
        .settings
        .validate()
        .map_err(|error| StoreError::Malformed(error.to_string()))?;
    Ok(stored)
}

pub fn from_doc(
    mut document: SettingsDoc,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<StoredPlatformSettings, StoreError> {
    require_current(document.document_schema_version)?;
    document.settings.concurrency = crate::rules::stored_concurrency_settings(
        document.concurrency,
        document.agent_open_concurrency,
    );
    let revision = crate::rules::stored_settings_revision(document.revision).ok_or_else(|| {
        StoreError::Malformed("platform settings revision must not be negative".into())
    })?;
    let changes = match document.setting_changes {
        Some(Bson::Document(metadata)) => {
            mongodb::bson::deserialize_from_document::<SettingChanges>(metadata)
                .ok()
                .filter(|metadata| {
                    crate::rules::attribution_applies(revision, metadata.coverage_revision)
                })
                .map(|metadata| metadata.entries)
                .unwrap_or_default()
        }
        _ => Default::default(),
    };
    Ok(StoredPlatformSettings {
        revision,
        settings: document.settings,
        changes,
    })
}

pub fn update_pipeline(
    schema_version: i64,
    settings: &PlatformSettings,
    changes: Option<(u64, &PlatformSettingChanges)>,
) -> Result<Vec<Document>, StoreError> {
    let concurrency = mongodb::bson::serialize_to_bson(&settings.concurrency)
        .map_err(|error| StoreError::Malformed(format!("platform concurrency: {error}")))?;
    let agent_open_concurrency = settings.concurrency.agent_open_concurrency.map(i32::from);
    let settings = mongodb::bson::serialize_to_bson(settings)
        .map_err(|error| StoreError::Malformed(format!("platform settings: {error}")))?;
    let mut set = doc! {
        "document_schema_version": schema_version,
        "settings": { "$literal": settings },
        "concurrency": { "$literal": concurrency },
        "agent_open_concurrency": { "$literal": agent_open_concurrency },
        "revision": { "$add": [{ "$ifNull": ["$revision", 0_i64] }, 1_i64] },
    };
    if let Some((revision, entries)) = changes {
        let metadata = mongodb::bson::serialize_to_bson(&SettingChanges {
            coverage_revision: revision,
            entries: entries.clone(),
        })
        .map_err(|error| StoreError::Malformed(format!("platform setting changes: {error}")))?;
        set.insert("setting_changes", doc! { "$literal": metadata });
    }
    Ok(vec![doc! { "$set": set }])
}
