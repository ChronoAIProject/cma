//! Snapshot-bounded owner pages with indexed immutable publication evidence.

use cma_types::SubjectId;
use futures_util::{Stream, TryStreamExt};
use mongodb::bson::Document;
use mongodb::options::ReadConcern;
use mongodb::{Client, Collection};

use crate::rules::{
    profile_page_has_next, profile_page_limit_allowed, summary_id_before, summary_page_end,
    summary_profile_row, summary_publication_row, summary_publication_source,
    summary_revision_order, SummaryPublicationRow,
};

use super::store::{
    ProfilePage, ProfilePageRequest, ProfileStoreError, ProfileSummary, PublishedProfileSummary,
};
use super::summary_query::profile_summary_query;
use super::ProfileError;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(15);

/// Reads owner profile summaries from a MongoDB snapshot.
pub struct SummaryReader<'a, P> {
    pub client: &'a Client,
    pub profiles: &'a Collection<Document>,
    pub revisions: &'a Collection<Document>,
    pub profile: fn(&Document) -> Result<P, ProfileStoreError>,
    pub revision: fn(&Document) -> Result<PublishedProfileSummary, ProfileStoreError>,
}

impl<P> SummaryReader<'_, P> {
    // formal: core — Validate the page size before reading within a Tokio deadline. | rules::profile_page_limit_allowed
    pub async fn read(
        &self,
        owner: &SubjectId,
        page: &ProfilePageRequest,
    ) -> Result<ProfilePage<ProfileSummary<P>>, ProfileStoreError> {
        if !profile_page_limit_allowed(page.limit) {
            return Err(ProfileError::new("invalid_page", "limit").into());
        }
        tokio::time::timeout(DEADLINE, self.snapshot(owner, page))
            .await
            .map_err(|_| ProfileStoreError::Unavailable("profile summary read timed out".into()))?
    }

    // formal: core — Open one MongoDB snapshot session and apply the verified query bounds while consuming its cursor. | rules::profile_summary_scan_bounds
    async fn snapshot(
        &self,
        owner: &SubjectId,
        page: &ProfilePageRequest,
    ) -> Result<ProfilePage<ProfileSummary<P>>, ProfileStoreError> {
        let unavailable =
            |error: mongodb::error::Error| ProfileStoreError::Unavailable(error.to_string());
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let query = profile_summary_query(self.revisions.name(), owner, page);
        let mut cursor = self
            .profiles
            .aggregate(query.pipeline)
            .read_concern(ReadConcern::snapshot())
            .max_time(DEADLINE)
            .batch_size(query.batch_size)
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        collect_summary_rows(
            cursor.stream(&mut session),
            owner,
            page.limit,
            self.profile,
            self.revision,
        )
        .await
    }
}

/// Decode the ordered row stream produced by the owner profile summary query.
// formal: core — Poll and decode BSON rows using the verified publication disposition, source, revision and owner and ID order checks, and page end. | rules::summary_publication_row
pub async fn collect_summary_rows<P>(
    mut stream: impl Stream<Item = mongodb::error::Result<Document>> + Unpin,
    owner: &SubjectId,
    limit: u16,
    profile: fn(&Document) -> Result<P, ProfileStoreError>,
    revision: fn(&Document) -> Result<PublishedProfileSummary, ProfileStoreError>,
) -> Result<ProfilePage<ProfileSummary<P>>, ProfileStoreError> {
    let unavailable =
        |error: mongodb::error::Error| ProfileStoreError::Unavailable(error.to_string());
    let corrupt = |detail: &str| ProfileStoreError::Corrupt(detail.into());
    let mut items: Vec<ProfileSummary<P>> = Vec::new();
    let mut ids = Vec::new();
    let mut revision_count = 0;
    let mut previous_revision = None;
    while let Some(envelope) = stream.try_next().await.map_err(unavailable)? {
        let row = envelope
            .get_document("source")
            .map_err(|_| corrupt("profile summary source is missing"))?;
        if envelope
            .get_bool("publication")
            .map_err(|_| corrupt("profile summary source kind is missing"))?
        {
            let (count, action) =
                summary_publication_row(revision_count, profile_page_has_next(items.len(), limit))
                    .map_err(corrupt)?;
            revision_count = count;
            // The extra profile is decoded to establish pagination. Its
            // publication rows are counted without decoding their revisions.
            if matches!(action, SummaryPublicationRow::Lookahead) {
                continue;
            }
            summary_publication_source(
                row.get_str("profile_id").ok(),
                ids.last().map(String::as_str),
            )
            .map_err(corrupt)?;
            let summary = revision(row)?;
            summary_revision_order(previous_revision, summary.revision).map_err(corrupt)?;
            previous_revision = Some(summary.revision);
            if matches!(action, SummaryPublicationRow::Latest) {
                items
                    .last_mut()
                    .ok_or_else(|| corrupt("profile summary has no profile"))?
                    .latest_revision = Some(summary);
            }
        } else {
            let decoded_profile = profile(row)?;
            let id = row
                .get_str("_id")
                .map_err(|_| corrupt("profile summary id is missing"))?;
            summary_profile_row(
                items.len(),
                limit,
                row.get_str("owner").ok(),
                owner.as_str(),
            )
            .map_err(corrupt)?;
            if ids
                .last()
                .is_some_and(|previous| !summary_id_before(previous.as_bytes(), id.as_bytes()))
            {
                return Err(corrupt("profile summary is outside its owner page"));
            }
            ids.push(id.to_owned());
            items.push(ProfileSummary {
                profile: decoded_profile,
                latest_revision: None,
            });
            revision_count = 0;
            previous_revision = None;
        }
    }
    let (items, next) = summary_page_end(items, ids, limit);
    Ok(ProfilePage { items, next })
}
