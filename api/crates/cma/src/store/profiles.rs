//! Shared document shape, indexes, and paging for schema-v1 profiles.

use crate::store::transaction_terminal::GuardedTerminal as _;

use cma_platform::profiles::lookup::profile_revision_lookup_filter;
pub(super) use cma_platform::profiles::lookup::{get_profile, get_revision};
pub(super) use cma_platform::profiles::publication_write::PublishError;
use cma_platform::profiles::publication_write::{self, PublicationSchema};

use layer2_core::ids::SubjectId;
use layer2_core::profiles::store::{ProfilePage, ProfilePageRequest, ProfileStoreError};
use mongodb::bson::{doc, Document};
use mongodb::options::{IndexOptions, ReadConcern};
use mongodb::{ClientSession, Collection, IndexModel};
use serde::de::DeserializeOwned;

use super::sandbox_mongo::{require_version, unsigned, MongoProfileStore, DOCUMENT_SCHEMA_VERSION};

mod page_reads;
pub(super) use page_reads::{list_profiles, list_revisions};

pub(super) const MAX_PROFILE_PAGE: u16 = 200;

pub(super) fn profile_indexes(prefix: &str) -> Vec<IndexModel> {
    vec![
        IndexModel::builder()
            .keys(doc! { "owner": 1, "updated_at": -1 })
            .options(
                IndexOptions::builder()
                    .name(format!("{prefix}_owner_updated"))
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "visibility": 1, "kind": 1, "updated_at": -1 })
            .options(
                IndexOptions::builder()
                    .name(format!("{prefix}_marketplace"))
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! {
                "visibility": 1,
                "retired_at": 1,
                "latest_published_at": -1,
                "name": 1,
                "_id": 1,
            })
            .options(
                IndexOptions::builder()
                    .name(format!("{prefix}_marketplace_order"))
                    .build(),
            )
            .build(),
        IndexModel::builder()
            .keys(doc! { "name": "text", "description": "text" })
            .options(
                IndexOptions::builder()
                    .name(format!("{prefix}_marketplace_text"))
                    .build(),
            )
            .build(),
    ]
}

pub(super) fn revision_indexes(prefix: &str) -> Vec<IndexModel> {
    vec![IndexModel::builder()
        .keys(doc! { "profile_id": 1, "revision": 1 })
        .options(
            IndexOptions::builder()
                .name(format!("{prefix}_profile_revision"))
                .unique(true)
                .build(),
        )
        .build()]
}

pub(super) async fn ensure_indexes(
    store: &MongoProfileStore,
) -> Result<(), layer2_core::StoreError> {
    let collections = [
        (&store.agent_profiles, profile_indexes("agent_profiles")),
        (
            &store.agent_revisions,
            revision_indexes("agent_profile_revisions"),
        ),
        (
            &store.workspace_profiles,
            profile_indexes("workspace_profiles"),
        ),
        (
            &store.workspace_revisions,
            revision_indexes("workspace_profile_revisions"),
        ),
        (&store.sandbox_profiles, profile_indexes("sandbox_profiles")),
        (
            &store.sandbox_revisions,
            revision_indexes("sandbox_profile_revisions"),
        ),
    ];
    for (collection, indexes) in collections {
        crate::store::schema::startup_indexes(collection, indexes)
            .await
            .map_err(|error| {
                layer2_core::StoreError::Unavailable(format!(
                    "profile indexes on {}: {error}",
                    collection.name()
                ))
            })?;
    }
    Ok(())
}

pub(super) async fn retire_profile(
    collection: &Collection<Document>,
    id: &str,
    owner: &SubjectId,
    retired_at: String,
) -> Result<(), ProfileStoreError> {
    cma_platform::profiles::retirement::retire_profile(
        collection,
        id,
        owner,
        retired_at,
        DOCUMENT_SCHEMA_VERSION,
    )
    .await
}

/// Paces a retry of initial publication after a confirmed-uncommitted
/// conflict. The competing initial publisher holds the same unpublished row
/// until it commits; the pause lets that commit land, so the retry reconciles
/// its revision one instead of exhausting the budget. Ordinary publication
/// keeps yielding.
pub(super) async fn retry_pause(attempt: usize, initial: bool) {
    if attempt == 0 {
        return;
    }
    if initial {
        let shift = u32::try_from(attempt - 1).unwrap_or(u32::MAX).min(4);
        tokio::time::sleep(std::time::Duration::from_millis(10 << shift)).await;
    } else {
        tokio::task::yield_now().await;
    }
}

/// Bounds the wait for an unknown commit to become majority-visible.
const UNKNOWN_COMMIT_READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Reads one exact row after a commit whose reply was lost. A read-only
/// successor transaction in the same causally consistent session retires any
/// open server state. Its majority read waits, within a bound, for the
/// session's commit time, so a row it returns is durable; a read outside the
/// session may not yet see a commit that applied.
pub(super) async fn read_after_unknown_commit(
    session: &mut ClientSession,
    collection: &Collection<Document>,
    filter: Document,
) -> Result<Option<Document>, ProfileStoreError> {
    session
        .start_transaction()
        .read_concern(ReadConcern::majority())
        .await
        .map_err(|error| ProfileStoreError::Unavailable(error.to_string()))?;
    let row = collection
        .find_one(filter)
        .max_time(UNKNOWN_COMMIT_READ_LIMIT)
        .session(&mut *session)
        .await;
    let _ = session.abort_guarded().await;
    row.map_err(|error| ProfileStoreError::Unavailable(error.to_string()))
}

pub(super) async fn get_revision_after_unknown_commit<T: DeserializeOwned>(
    session: &mut ClientSession,
    collection: &Collection<Document>,
    profile_id: &str,
    revision: u32,
    decode: fn(&Document) -> Result<T, ProfileStoreError>,
) -> Result<Option<T>, ProfileStoreError> {
    read_after_unknown_commit(
        session,
        collection,
        profile_revision_lookup_filter(profile_id, revision),
    )
    .await?
    .as_ref()
    .map(decode)
    .transpose()
}

pub(super) async fn advance_publication(
    collection: &Collection<Document>,
    session: &mut ClientSession,
    id: &str,
    expected: u64,
    published_at: &str,
    initial_only: bool,
) -> Result<(Document, u32), PublishError> {
    publication_write::advance_publication(
        collection,
        session,
        PublicationSchema {
            version: DOCUMENT_SCHEMA_VERSION,
            require_version,
        },
        id,
        expected,
        published_at,
        initial_only,
    )
    .await
}
