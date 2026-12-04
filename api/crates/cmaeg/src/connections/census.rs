//! The owner's complete Gateway record census. Account erasure needs proof
//! that no record of the owner survives in any state, which the ordinary
//! listing cannot give: it shows only ready connections without a channel.
use super::{ConnectionService, Error};
use crate::{auth::Creator, records::RecordError};
use serde::Serialize;
use std::collections::BTreeSet;
use utoipa::ToSchema;

/// Records read per page, and the most pages one census may read.
const PAGE: usize = 100;
const MAX_PAGES: usize = 1_000;

/// How many records the owner holds in each Gateway record store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, ToSchema)]
pub struct OwnerCensus {
    /// Connection records the owner holds, in every status and record kind.
    pub connections: u64,
    /// Channel records the owner holds or the owner's connections reference.
    pub channels: u64,
    /// Always true: a partial read is an error, never a smaller count.
    pub complete: bool,
}

impl ConnectionService {
    /// Count every connection and channel record of the owner. Each store is
    /// read to its end; any failed or inconsistent page fails the census.
    pub async fn owner_census(&self, owner: &Creator) -> Result<OwnerCensus, Error> {
        let mut referenced = BTreeSet::new();
        let mut connections = 0_u64;
        let mut after: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let heads = self
                .store
                .page(Some(&owner.subject), after.as_deref())
                .await?;
            for head in &heads {
                if head.owner != owner.subject {
                    return Err(Error::Unavailable);
                }
                connections += 1;
                // Other stores keep their own record kinds here; they count as
                // the owner's records but reference no channel.
                match self.store.connection(&head.record_id).await {
                    Ok((record, _)) => referenced.extend(record.channel_record),
                    Err(Error::NotFound) => {}
                    Err(error) => return Err(error),
                }
            }
            if heads.len() < PAGE {
                let channels = self.channel_census(&owner.subject, referenced).await?;
                return Ok(OwnerCensus {
                    connections,
                    channels,
                    complete: true,
                });
            }
            after = heads.last().map(|head| head.record_id.clone());
        }
        Err(Error::Unavailable)
    }

    /// Channel records the owner holds, plus each record the owner's
    /// connections reference that still exists under another owner.
    async fn channel_census(
        &self,
        owner: &str,
        mut referenced: BTreeSet<String>,
    ) -> Result<u64, Error> {
        let records = &self.management.records;
        let mut channels = 0_u64;
        let mut after: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let heads = records
                .list_observed(Some(owner), after.as_deref(), PAGE)
                .await
                .map_err(|_| Error::Unavailable)?;
            for head in &heads {
                if head.owner != owner {
                    return Err(Error::Unavailable);
                }
                channels += 1;
                referenced.remove(&head.record_id);
            }
            if heads.len() < PAGE {
                for id in referenced {
                    let url = records.record_url(&id).map_err(|_| Error::Unavailable)?;
                    match records.get(url.as_str()).await {
                        Ok(_) => channels += 1,
                        Err(RecordError::NotFound) => {}
                        Err(_) => return Err(Error::Unavailable),
                    }
                }
                return Ok(channels);
            }
            after = heads.last().map(|head| head.record_id.clone());
        }
        Err(Error::Unavailable)
    }
}
