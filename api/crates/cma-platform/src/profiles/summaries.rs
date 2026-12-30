//! Snapshot-bounded owner pages with indexed immutable publication evidence.

use cma_types::SubjectId;
use futures_util::{Stream, TryStreamExt};
use mongodb::bson::Document;
use mongodb::options::ReadConcern;
use mongodb::{Client, Collection};

use crate::rules::profile_page_limit_allowed;

use super::store::{
    ProfilePage, ProfilePageRequest, ProfileStoreError, ProfileSummary, PublishedProfileSummary,
};
use super::summary_query::profile_summary_query;
use super::ProfileError;
use std::time::Duration;

const DEADLINE: Duration = Duration::from_secs(15);

pub struct SummaryReader<'a, P> {
    pub client: &'a Client,
    pub profiles: &'a Collection<Document>,
    pub revisions: &'a Collection<Document>,
    pub profile: fn(&Document) -> Result<P, ProfileStoreError>,
    pub revision: fn(&Document) -> Result<PublishedProfileSummary, ProfileStoreError>,
}

impl<P> SummaryReader<'_, P> {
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
            revision_count += 1;
            if revision_count > 2 {
                return Err(corrupt(
                    "profile summary revision is outside its source page",
                ));
            }
            // The extra profile establishes only pagination. The prior
            // list path validated that profile, but never its revisions.
            if items.len() > usize::from(limit) {
                continue;
            }
            if row.get_str("profile_id").ok() != ids.last().map(String::as_str) {
                return Err(corrupt("profile summary revision has the wrong source"));
            }
            let summary = revision(row)?;
            if previous_revision.is_some_and(|number| number <= summary.revision) {
                return Err(corrupt("profile summary revisions are not newest first"));
            }
            previous_revision = Some(summary.revision);
            if revision_count == 1 {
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
            if items.len() > usize::from(limit)
                || row.get_str("owner").ok() != Some(owner.as_str())
                || ids.last().is_some_and(|previous| previous.as_str() >= id)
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
    let next = if items.len() > usize::from(limit) {
        items.pop();
        ids.pop();
        ids.pop()
    } else {
        None
    };
    Ok(ProfilePage { items, next })
}
