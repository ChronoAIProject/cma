//! Settings writes serialize operator updates with liability in the caller's transaction.

use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use crate::platform::PlatformSettings;
use crate::rules::settings_fence_matched;
use crate::settings_defaults::InitialSettings;
use crate::StoreError;

#[derive(Debug)]
pub enum Error {
    Driver(mongodb::error::Error),
    Unreadable,
}

/// Acquired anew within each attempt; never retain this across commit or retry.
#[derive(Debug)]
pub struct ProtectedSettings {
    document: Document,
    settings: PlatformSettings,
}

impl ProtectedSettings {
    // formal: no decision — Return the borrowed settings document.
    pub fn document(&self) -> &Document {
        &self.document
    }

    // formal: no decision — Return the borrowed decoded settings.
    pub fn settings(&self) -> &PlatformSettings {
        &self.settings
    }
}

/// Read or insert the settings singleton in the caller's active transaction.
pub async fn read_or_bootstrap(
    collection: &Collection<Document>,
    initial: InitialSettings,
    session: &mut ClientSession,
    schema_version: i64,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<ProtectedSettings, Error> {
    let document = match collection
        .find_one(doc! {"_id": "platform"})
        .session(&mut *session)
        .await
        .map_err(Error::Driver)?
    {
        Some(document) => document,
        None => {
            let settings = mongodb::bson::serialize_to_bson(&initial.platform())
                .map_err(|_| Error::Unreadable)?;
            let document = doc! {
                "_id": "platform", "document_schema_version": schema_version,
                "revision": 0_i64, "settings": settings,
            };
            collection
                .insert_one(&document)
                .session(&mut *session)
                .await
                .map_err(Error::Driver)?;
            document
        }
    };
    let settings = super::read_settings(document.clone(), require_current)
        .map_err(|_| Error::Unreadable)?
        .settings;
    Ok(ProtectedSettings { document, settings })
}

/// Read or bootstrap the singleton, then write its admission fence.
pub async fn acquire(
    collection: &Collection<Document>,
    initial: InitialSettings,
    session: &mut ClientSession,
    schema_version: i64,
    require_current: fn(i64) -> Result<(), StoreError>,
) -> Result<ProtectedSettings, Error> {
    let protected = read_or_bootstrap(
        collection,
        initial,
        session,
        schema_version,
        require_current,
    )
    .await?;
    increment(
        collection,
        "admission_policy_fence",
        session,
        schema_version,
    )
    .await?;
    Ok(protected)
}

/// Also used by existing model-budget writers. Missing/invalid evidence never
/// becomes an upsert, and the field must change even when policy is unlimited.
pub async fn increment(
    collection: &Collection<Document>,
    counter: &str,
    session: &mut ClientSession,
    schema_version: i64,
) -> Result<(), Error> {
    let result = collection
        .update_one(
            doc! {
                "_id": "platform", "document_schema_version": schema_version,
                "$or": [
                    {counter: {"$exists": false}},
                    {counter: {"$type": ["int", "long"], "$gte": 0_i64, "$lt": i64::MAX}},
                ],
            },
            doc! {"$inc": {counter: 1_i64}},
        )
        .session(session)
        .await
        .map_err(Error::Driver)?;
    if !settings_fence_matched(result.matched_count) {
        return Err(Error::Unreadable);
    }
    Ok(())
}
