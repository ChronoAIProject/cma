//! Insert a Marketplace fork under the retained source's exact guards.

use mongodb::{bson::Document, Client, Database};

use crate::rules::marketplace_fork_guard_collections;

use super::{
    draft_admission::{Error, Mutation},
    draft_pins::{Pin, Pins},
    mongo_marketplace::ForkInsert,
    MarketplaceError,
};

/// Continue through the caller's guarded transaction with the original pin set.
#[async_trait::async_trait]
pub trait MarketplaceForkTransaction: Sync {
    async fn insert(
        &self,
        client: &Client,
        database: &Database,
        pins: Pins,
        mutation: &Mutation,
    ) -> Result<Option<Document>, Error>;
}

// formal: blocked — The MongoDB transaction confirms both source guards and the fork insert. | rules::marketplace_fork_guard_collections
pub async fn insert_fork(
    port: &impl MarketplaceForkTransaction,
    client: &Client,
    write: ForkInsert<'_>,
) -> Result<(), MarketplaceError> {
    let pin = Pin::new(write.source_kind, write.source_id, write.source_revision);
    let (aggregate, revision) = marketplace_fork_guard_collections(write.source_kind);
    let mut pins = Pins::strict(pin);
    pins.guard(aggregate, write.aggregate_guard);
    pins.guard(revision, write.revision_guard);
    let database = client.database(&write.collection.namespace().db);
    port.insert(
        client,
        &database,
        pins,
        &Mutation::Insert {
            collection: write.collection.clone(),
            document: write.document,
        },
    )
    .await
    .map(|_| ())
    .map_err(|error| match error {
        Error::ReferenceUnavailable => MarketplaceError::NotFound,
        Error::Driver(error) => MarketplaceError::Unavailable(error.to_string()),
    })
}
