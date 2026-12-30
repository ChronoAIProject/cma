//! Bind the platform settings admission fence to the active storage schema.

use cma_platform::settings_storage::barrier;
use mongodb::{bson::Document, ClientSession, Collection};

use super::{schema, settings_defaults::InitialSettings};

pub(super) use barrier::{Error, ProtectedSettings};

pub(super) async fn read_or_bootstrap(
    collection: &Collection<Document>,
    initial: InitialSettings,
    session: &mut ClientSession,
) -> Result<ProtectedSettings, Error> {
    barrier::read_or_bootstrap(
        collection,
        initial,
        session,
        schema::DOCUMENT_SCHEMA_VERSION,
        schema::require_current,
    )
    .await
}

pub(super) async fn acquire(
    collection: &Collection<Document>,
    initial: InitialSettings,
    session: &mut ClientSession,
) -> Result<ProtectedSettings, Error> {
    barrier::acquire(
        collection,
        initial,
        session,
        schema::DOCUMENT_SCHEMA_VERSION,
        schema::require_current,
    )
    .await
}

pub(super) async fn increment(
    collection: &Collection<Document>,
    counter: &str,
    session: &mut ClientSession,
) -> Result<(), Error> {
    barrier::increment(
        collection,
        counter,
        session,
        schema::DOCUMENT_SCHEMA_VERSION,
    )
    .await
}

#[cfg(test)]
pub(super) mod test_support;

#[cfg(test)]
mod mongo_tests;
