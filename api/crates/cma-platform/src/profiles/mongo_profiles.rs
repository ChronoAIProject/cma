//! MongoDB profile readback after an unknown publication commit.

use async_trait::async_trait;
use futures_util::future::BoxFuture;
use mongodb::bson::Document;
use mongodb::options::ReadConcern;
use mongodb::{ClientSession, Collection};
use serde::de::DeserializeOwned;
use std::time::Duration;

use super::{lookup::profile_revision_lookup_filter, ProfileStoreError};

/// Bounds the wait for an unknown commit to become majority-visible.
const UNKNOWN_COMMIT_READ_LIMIT: Duration = Duration::from_secs(5);

pub type GuardedReadAbort = for<'a> fn(&'a mut ClientSession) -> BoxFuture<'a, ()>;

/// Operations for reading the successor snapshot in the same causal session.
#[async_trait]
pub trait UnknownCommitRead: Send {
    async fn start_majority(&mut self) -> Result<(), ProfileStoreError>;
    async fn read_exact(
        &mut self,
        filter: Document,
        max_time: Duration,
    ) -> Result<Option<Document>, ProfileStoreError>;
    async fn abort(&mut self);
}

/// Read the majority-visible row and end the read even when the lookup fails.
// formal: no decision — Forward the exact filter and the fixed deadline in the established MongoDB call order.
pub async fn read_unknown_commit(
    port: &mut impl UnknownCommitRead,
    filter: Document,
) -> Result<Option<Document>, ProfileStoreError> {
    port.start_majority().await?;
    let row = port.read_exact(filter, UNKNOWN_COMMIT_READ_LIMIT).await;
    port.abort().await;
    row
}

struct MongoRead<'a> {
    session: &'a mut ClientSession,
    collection: &'a Collection<Document>,
    abort_guarded: GuardedReadAbort,
}

#[async_trait]
impl UnknownCommitRead for MongoRead<'_> {
    // formal: no decision — Start a majority read on the supplied MongoDB session.
    async fn start_majority(&mut self) -> Result<(), ProfileStoreError> {
        self.session
            .start_transaction()
            .read_concern(ReadConcern::majority())
            .await
            .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))
    }

    // formal: no decision — Execute the fixed MongoDB point read and preserve the driver outcome.
    async fn read_exact(
        &mut self,
        filter: Document,
        max_time: Duration,
    ) -> Result<Option<Document>, ProfileStoreError> {
        self.collection
            .find_one(filter)
            .max_time(max_time)
            .session(&mut *self.session)
            .await
            .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))
    }

    // formal: no decision — Delegate termination to the caller's guarded abort.
    async fn abort(&mut self) {
        (self.abort_guarded)(self.session).await;
    }
}

/// A majority read in the same causally consistent session waits for the
/// commit time. A read outside that session may race an already applied commit.
// formal: no decision — Connect the provisioned session, collection and abort operation to the MongoDB read.
pub async fn read_after_unknown_commit(
    session: &mut ClientSession,
    collection: &Collection<Document>,
    filter: Document,
    abort_guarded: GuardedReadAbort,
) -> Result<Option<Document>, ProfileStoreError> {
    read_unknown_commit(
        &mut MongoRead {
            session,
            collection,
            abort_guarded,
        },
        filter,
    )
    .await
}

// formal: core — Bind the exact immutable revision key before the causal read. | rules::profile_revision_lookup_key
pub async fn get_revision_after_unknown_commit<T: DeserializeOwned>(
    session: &mut ClientSession,
    collection: &Collection<Document>,
    profile_id: &str,
    revision: u32,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
    abort_guarded: GuardedReadAbort,
) -> Result<Option<T>, ProfileStoreError> {
    read_after_unknown_commit(
        session,
        collection,
        profile_revision_lookup_filter(profile_id, revision),
        abort_guarded,
    )
    .await?
    .as_ref()
    .map(decode)
    .transpose()
}
