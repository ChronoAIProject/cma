//! Settings admission operations sharing the active storage schema.

use mongodb::{bson::Document, ClientSession, Collection};

use crate::{settings_defaults::InitialSettings, StoreError};

use super::barrier;
pub use super::barrier::{Error, ProtectedSettings};

/// The schema properties required by the singleton admission barrier.
pub struct SettingsAdmission {
    pub(super) version: i64,
    pub(super) require_current: fn(i64) -> Result<(), StoreError>,
}

impl SettingsAdmission {
    // formal: no decision — Retain the caller's schema version and validator.
    pub const fn new(version: i64, require_current: fn(i64) -> Result<(), StoreError>) -> Self {
        Self {
            version,
            require_current,
        }
    }

    // formal: no decision — Forward the active schema and caller's transaction to the existing barrier.
    pub async fn read_or_bootstrap(
        &self,
        collection: &Collection<Document>,
        initial: InitialSettings,
        session: &mut ClientSession,
    ) -> Result<ProtectedSettings, Error> {
        barrier::read_or_bootstrap(
            collection,
            initial,
            session,
            self.version,
            self.require_current,
        )
        .await
    }

    // formal: no decision — Forward the active schema and caller's transaction to the existing fence acquisition.
    pub async fn acquire(
        &self,
        collection: &Collection<Document>,
        initial: InitialSettings,
        session: &mut ClientSession,
    ) -> Result<ProtectedSettings, Error> {
        barrier::acquire(
            collection,
            initial,
            session,
            self.version,
            self.require_current,
        )
        .await
    }

    // formal: no decision — Forward the counter name and active schema to the existing fence write.
    pub async fn increment(
        &self,
        collection: &Collection<Document>,
        counter: &str,
        session: &mut ClientSession,
    ) -> Result<(), Error> {
        barrier::increment(collection, counter, session, self.version).await
    }
}
