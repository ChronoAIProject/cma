//! Settings writes serialize operator updates with liability in the caller's transaction.

use layer2_core::PlatformSettings;
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::{schema::DOCUMENT_SCHEMA_VERSION, settings_defaults::InitialSettings};

mod to_cma_core_store;
pub(super) use to_cma_core_store::increment;
pub(super) use to_cma_core_store::Error;

/// Acquired anew within each attempt; never retain this across commit or retry.
#[derive(Debug)]
pub(super) struct ProtectedSettings {
    document: Document,
    settings: PlatformSettings,
}

impl ProtectedSettings {
    pub(super) fn document(&self) -> &Document {
        &self.document
    }

    pub(super) fn settings(&self) -> &PlatformSettings {
        &self.settings
    }
}

pub(super) async fn read_or_bootstrap(
    collection: &Collection<Document>,
    initial: InitialSettings,
    session: &mut ClientSession,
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
                "_id": "platform", "document_schema_version": DOCUMENT_SCHEMA_VERSION,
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
    let settings = super::settings::read_settings(document.clone())
        .map_err(|_| Error::Unreadable)?
        .settings;
    Ok(ProtectedSettings { document, settings })
}

pub(super) async fn acquire(
    collection: &Collection<Document>,
    initial: InitialSettings,
    session: &mut ClientSession,
) -> Result<ProtectedSettings, Error> {
    let protected = read_or_bootstrap(collection, initial, session).await?;
    increment(collection, "admission_policy_fence", session).await?;
    Ok(protected)
}

#[cfg(test)]
pub(super) mod test_support;

#[cfg(test)]
mod mongo_tests;
