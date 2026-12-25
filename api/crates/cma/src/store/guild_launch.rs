//! Majority-durable Guild launch grants. The grant document is the only
//! fence: whatever ends a grant writes it, and MongoDB orders those writes.
use futures_util::TryStreamExt;
use layer2_core::{
    guild_shares::{
        launch::{
            GuildLaunchAccess, GuildLaunchEnd, GuildLaunchEndReason, GuildLaunchGrant,
            GuildLaunchGrantId, GuildLaunchGrantInsert, GuildLaunchGrantState,
            GuildLaunchGrantStore,
        },
        GuildShareError, GuildShareId,
    },
    AgentId, SubjectId,
};
use mongodb::{
    bson::{deserialize_from_document, doc, DateTime, Document},
    ClientSession, Collection, Database,
};
use serde::{Deserialize, Serialize};

use super::durability::majority_collection;

#[path = "guild_launch_ending.rs"]
mod ending_store;
#[path = "guild_launch_marks.rs"]
mod marks;
#[path = "guild_launch_start.rs"]
pub(super) mod start;
#[path = "guild_launch_uses.rs"]
mod uses;

pub(crate) use ending_store::MongoGuildLaunchEndingStore;
pub(crate) use marks::MongoGuildLaunchMarkStore;
pub(crate) use uses::MongoGuildLaunchUseStore;

pub(crate) const GRANTS: &str = "guild_launch_grants";
pub(crate) const USES: &str = "guild_launch_uses";
/// One notice for each ended grant. Written by the ending rounds, and
/// removed by the rounds that take shares back or by its own deadline.
pub(crate) const ARCHIVE_TODOS: &str = "guild_archive_todos";
pub(crate) const COLLECTIONS: [&str; 3] = [GRANTS, USES, ARCHIVE_TODOS];
/// What is recorded against a use while it holds its share. Created by its
/// own schema step, which serving shares requires like the steps before it.
pub(crate) const MARKS: &str = "guild_launch_marks";
const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    owner: String,
    guild_workspace_id: String,
    share_id: String,
    agent_id: String,
    mapping_version: i64,
    access: GuildLaunchAccess,
    state: GuildLaunchGrantState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end: Option<GuildLaunchEnd>,
    granted_at: String,
    expires_at: String,
    used_total: i64,
    usage_day: String,
    used_today: i64,
    admission_fence: i64,
    key_sha256: String,
    /// Left out when there is none. A process from before this field cannot
    /// read a grant that has it, so only those grants are written with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    owner_last_disabled_at: Option<DateTime>,
}

fn stored(value: u64) -> Result<i64, GuildShareError> {
    i64::try_from(value).map_err(|_| GuildShareError::Unavailable)
}

fn read(value: i64) -> Result<u64, GuildShareError> {
    u64::try_from(value).map_err(|_| GuildShareError::Unavailable)
}

impl Record {
    fn new(grant: &GuildLaunchGrant) -> Result<Self, GuildShareError> {
        grant.validate().map_err(|_| GuildShareError::Unavailable)?;
        Ok(Self {
            id: grant.grant_id.to_string(),
            document_schema_version: SCHEMA_VERSION,
            owner: grant.owner.to_string(),
            guild_workspace_id: grant.guild_workspace_id.clone(),
            share_id: grant.share_id.to_string(),
            agent_id: grant.agent_id.to_string(),
            mapping_version: stored(grant.mapping_version)?,
            access: grant.access,
            state: grant.state,
            end: grant.end.clone(),
            granted_at: grant.granted_at.clone(),
            expires_at: grant.expires_at.clone(),
            used_total: stored(grant.used_total)?,
            usage_day: grant.usage_day.clone(),
            used_today: stored(grant.used_today)?,
            admission_fence: stored(grant.admission_fence)?,
            key_sha256: grant.key_sha256.clone(),
            owner_last_disabled_at: grant.owner_last_disabled_ms.map(DateTime::from_millis),
        })
    }

    fn decode(self) -> Result<GuildLaunchGrant, GuildShareError> {
        if self.document_schema_version != SCHEMA_VERSION {
            return Err(GuildShareError::Unavailable);
        }
        let grant = GuildLaunchGrant {
            grant_id: GuildLaunchGrantId(self.id),
            owner: SubjectId::new(self.owner),
            guild_workspace_id: self.guild_workspace_id,
            share_id: GuildShareId(self.share_id),
            agent_id: AgentId(self.agent_id),
            mapping_version: read(self.mapping_version)?,
            access: self.access,
            state: self.state,
            end: self.end,
            granted_at: self.granted_at,
            expires_at: self.expires_at,
            used_total: read(self.used_total)?,
            usage_day: self.usage_day,
            used_today: read(self.used_today)?,
            admission_fence: read(self.admission_fence)?,
            key_sha256: self.key_sha256,
            owner_last_disabled_ms: self.owner_last_disabled_at.map(DateTime::timestamp_millis),
        };
        grant.validate().map_err(|_| GuildShareError::Unavailable)?;
        Ok(grant)
    }
}

fn unavailable(_: mongodb::error::Error) -> GuildShareError {
    GuildShareError::Unavailable
}

/// The server's clock in the model's time format. Expiry and the UTC day are
/// decided here, never on a replica's own clock.
pub(in crate::store) fn server_now() -> Document {
    doc! {"$dateToString":{"format":"%Y-%m-%dT%H:%M:%SZ","date":"$$NOW","timezone":"UTC"}}
}

fn ending(reason: GuildLaunchEndReason) -> Vec<Document> {
    vec![doc! {"$set":{"state":GuildLaunchGrantState::Ended.as_str(),
    "end":{"reason":reason.as_str(),"at":server_now(),"phase":"stopping"}}}]
}

/// Ends the share's active grant inside the transaction that changes the
/// share, so no grant outlives the share version it was bound to.
pub(super) async fn end_for_share(
    database: &Database,
    share: &GuildShareId,
    session: &mut ClientSession,
) -> mongodb::error::Result<()> {
    majority_collection::<Document>(database, GRANTS)
        .update_one(
            doc! {"share_id":share.as_str(),"state":GuildLaunchGrantState::Active.as_str()},
            ending(GuildLaunchEndReason::ShareChanged),
        )
        .session(session)
        .await
        .map(|_| ())
}

pub(crate) struct MongoGuildLaunchGrantStore {
    database: Database,
    records: Collection<Record>,
}

impl MongoGuildLaunchGrantStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            database: database.clone(),
            records: majority_collection(database, GRANTS),
        }
    }

    async fn one(&self, filter: Document) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        self.records
            .find_one(filter)
            .await
            .map_err(unavailable)?
            .map(Record::decode)
            .transpose()
    }
}

#[async_trait::async_trait]
impl GuildLaunchGrantStore for MongoGuildLaunchGrantStore {
    async fn now(&self) -> Result<String, GuildShareError> {
        let mut rows = self
            .database
            .aggregate([
                doc! {"$documents":[{}]},
                doc! {"$project":{"now":server_now()}},
            ])
            .await
            .map_err(unavailable)?;
        let row = rows.try_next().await.map_err(unavailable)?;
        row.and_then(|row| row.get_str("now").ok().map(str::to_owned))
            .ok_or(GuildShareError::Unavailable)
    }

    async fn insert(
        &self,
        grant: &GuildLaunchGrant,
    ) -> Result<GuildLaunchGrantInsert, GuildShareError> {
        match self.records.insert_one(Record::new(grant)?).await {
            Ok(_) => Ok(GuildLaunchGrantInsert::Inserted),
            // Either unique index may have refused; the request key decides.
            Err(error) if super::sandbox_mongo::is_duplicate_key(&error) => Ok(
                match self.for_key(&grant.share_id, &grant.key_sha256).await? {
                    Some(_) => GuildLaunchGrantInsert::KeyUsed,
                    None => GuildLaunchGrantInsert::ActiveExists,
                },
            ),
            Err(error) => Err(unavailable(error)),
        }
    }

    async fn get(
        &self,
        id: &GuildLaunchGrantId,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        self.one(doc! {"_id":id.as_str()}).await
    }

    async fn for_key(
        &self,
        share: &GuildShareId,
        key_sha256: &str,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        self.one(doc! {"share_id":share.as_str(),"key_sha256":key_sha256})
            .await
    }

    async fn active(
        &self,
        share: &GuildShareId,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        self.one(doc! {"share_id":share.as_str(),"state":GuildLaunchGrantState::Active.as_str()})
            .await
    }

    async fn list(
        &self,
        share: &GuildShareId,
        after: Option<&GuildLaunchGrant>,
        limit: usize,
    ) -> Result<Vec<GuildLaunchGrant>, GuildShareError> {
        let mut filter = doc! {"share_id":share.as_str()};
        if let Some(after) = after {
            filter.insert(
                "$or",
                vec![
                    doc! {"granted_at":{"$lt":&after.granted_at}},
                    doc! {"granted_at":&after.granted_at,"_id":{"$lt":after.grant_id.as_str()}},
                ],
            );
        }
        let mut cursor = self
            .records
            .find(filter)
            .sort(doc! {"granted_at":-1,"_id":-1})
            .limit(i64::try_from(limit).map_err(|_| GuildShareError::Unavailable)?)
            .await
            .map_err(unavailable)?;
        let mut grants = Vec::new();
        while let Some(record) = cursor.try_next().await.map_err(unavailable)? {
            grants.push(record.decode()?);
        }
        Ok(grants)
    }

    async fn end(
        &self,
        id: &GuildLaunchGrantId,
        reason: GuildLaunchEndReason,
    ) -> Result<Option<GuildLaunchGrant>, GuildShareError> {
        let mut filter = doc! {"_id":id.as_str(),"state":GuildLaunchGrantState::Active.as_str()};
        if reason == GuildLaunchEndReason::Expired {
            filter.insert("$expr", doc! {"$lte":["$expires_at",server_now()]});
        }
        self.records
            .update_one(filter, ending(reason))
            .await
            .map_err(unavailable)?;
        self.get(id).await
    }

    async fn end_for_owner(
        &self,
        owner: &SubjectId,
        until: &str,
    ) -> Result<usize, GuildShareError> {
        // Stamps are compared as text, so only one in the stored format
        // may bound them.
        if layer2_core::seconds_from_rfc3339(until).is_none() {
            return Err(GuildShareError::Unavailable);
        }
        let active = GuildLaunchGrantState::Active.as_str();
        let ended = self
            .records
            .update_many(
                doc! {"owner":owner.as_str(),"state":active,"granted_at":{"$lte":until}},
                ending(GuildLaunchEndReason::Revoked),
            )
            .await
            .map_err(unavailable)?;
        usize::try_from(ended.modified_count).map_err(|_| GuildShareError::Unavailable)
    }

    async fn end_if_given_by(
        &self,
        id: &GuildLaunchGrantId,
        until: &str,
    ) -> Result<bool, GuildShareError> {
        if layer2_core::seconds_from_rfc3339(until).is_none() {
            return Err(GuildShareError::Unavailable);
        }
        let active = GuildLaunchGrantState::Active.as_str();
        let ended = self
            .records
            .update_one(
                doc! {"_id":id.as_str(),"state":active,"granted_at":{"$lte":until}},
                ending(GuildLaunchEndReason::Revoked),
            )
            .await
            .map_err(unavailable)?;
        Ok(ended.modified_count == 1)
    }

    async fn unreadable(&self, share: &GuildShareId) -> Result<bool, GuildShareError> {
        // Read as stored: a typed read of such a grant fails like a store
        // that is out of reach.
        let stored = self.records.clone_with_type::<Document>();
        let grants = stored.find(doc! {"share_id":share.as_str()}).await;
        let mut grants = grants.map_err(unavailable)?;
        while let Some(row) = grants.try_next().await.map_err(unavailable)? {
            let read = deserialize_from_document::<Record>(row);
            if !read.is_ok_and(|record| record.decode().is_ok()) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
#[path = "guild_launch_authority_tests.rs"]
pub(super) mod authority_tests;
#[cfg(test)]
#[path = "guild_launch_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "guild_launch_tests.rs"]
mod tests;
