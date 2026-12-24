//! Majority-durable records of the run keys Guild has presented. A key has
//! one record for a share, and a share one that has not settled; the unique
//! indexes hold both whatever the writers believe.
use futures_util::TryStreamExt;
use layer2_core::{
    guild_shares::{
        launch::{
            GuildLaunchGrantId, GuildLaunchUse, GuildLaunchUseId, GuildLaunchUseState,
            GuildLaunchUseStore, REFUSALS_KEPT,
        },
        GuildShareError, GuildShareId,
    },
    ids::{AgentCommandId, AgentResponseId},
    AgentId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    Collection, Database,
};
use serde::{Deserialize, Serialize};

use super::{read, stored, unavailable, USES};
use crate::store::durability::majority_collection;

const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UseRecord {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grant_id: Option<String>,
    share_id: String,
    agent_id: String,
    use_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    response_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    turn_sequence: Option<i64>,
    state: GuildLaunchUseState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refusal: Option<String>,
    /// True exactly while the use holds its share.
    open: bool,
    admitted_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    started_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    settled_at: Option<String>,
}

impl UseRecord {
    pub(super) fn new(row: &GuildLaunchUse) -> Result<Self, GuildShareError> {
        row.validate()?;
        Ok(Self {
            id: row.use_id.to_string(),
            document_schema_version: SCHEMA_VERSION,
            owner: row.owner.to_string(),
            grant_id: row.grant_id.as_ref().map(ToString::to_string),
            share_id: row.share_id.to_string(),
            agent_id: row.agent_id.to_string(),
            use_key: row.use_key.clone(),
            command_id: row.command_id.as_ref().map(ToString::to_string),
            response_id: row.response_id.as_ref().map(ToString::to_string),
            turn_sequence: row.turn_sequence.map(stored).transpose()?,
            state: row.state,
            refusal: row.refusal.clone(),
            open: row.state.open(),
            admitted_at: row.admitted_at.clone(),
            started_at: row.started_at.clone(),
            settled_at: row.settled_at.clone(),
        })
    }

    pub(super) fn decode(self) -> Result<GuildLaunchUse, GuildShareError> {
        if self.document_schema_version != SCHEMA_VERSION || self.open != self.state.open() {
            return Err(GuildShareError::Unavailable);
        }
        let row = GuildLaunchUse {
            use_id: GuildLaunchUseId(self.id),
            owner: SubjectId::new(self.owner),
            grant_id: self.grant_id.map(GuildLaunchGrantId),
            share_id: GuildShareId(self.share_id),
            agent_id: AgentId(self.agent_id),
            use_key: self.use_key,
            command_id: self.command_id.map(AgentCommandId),
            response_id: self.response_id.map(AgentResponseId),
            turn_sequence: self.turn_sequence.map(read).transpose()?,
            state: self.state,
            refusal: self.refusal,
            admitted_at: self.admitted_at,
            started_at: self.started_at,
            settled_at: self.settled_at,
        };
        row.validate()?;
        Ok(row)
    }
}

pub(crate) struct MongoGuildLaunchUseStore {
    records: Collection<UseRecord>,
}

impl MongoGuildLaunchUseStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            records: majority_collection(database, USES),
        }
    }

    async fn one(&self, filter: Document) -> Result<Option<GuildLaunchUse>, GuildShareError> {
        self.records
            .find_one(filter)
            .await
            .map_err(unavailable)?
            .map(UseRecord::decode)
            .transpose()
    }

    /// Keeps the share within `REFUSALS_KEPT` refusals that never had a
    /// command. At that number the oldest gives way, but only once it has
    /// stood its time; otherwise the new one is not recorded. The count is
    /// read, not locked: writers racing here can leave a few more.
    async fn make_room(&self, refused: &GuildLaunchUse) -> Result<(), GuildShareError> {
        let kept = u64::try_from(REFUSALS_KEPT).map_err(|_| GuildShareError::Unavailable)?;
        let mut bare = doc! {"share_id":refused.share_id.as_str(),
        "state":GuildLaunchUseState::Refused.as_str(),"command_id":{"$exists":false}};
        let held = self
            .records
            .count_documents(bare.clone())
            .limit(kept)
            .await
            .map_err(unavailable)?;
        if held < kept {
            return Ok(());
        }
        let before = refused.outlasts().ok_or(GuildShareError::Unavailable)?;
        bare.insert("admitted_at", doc! {"$lt":before});
        // Read as a plain document, so one that cannot be decoded still goes.
        self.records
            .clone_with_type::<Document>()
            .find_one_and_delete(bare)
            .sort(doc! {"admitted_at":1})
            .await
            .map_err(unavailable)?
            .map(drop)
            .ok_or(GuildShareError::Unavailable)
    }
}

#[async_trait::async_trait]
impl GuildLaunchUseStore for MongoGuildLaunchUseStore {
    async fn for_key(
        &self,
        share: &GuildShareId,
        use_key: &str,
    ) -> Result<Option<GuildLaunchUse>, GuildShareError> {
        self.one(doc! {"share_id":share.as_str(),"use_key":use_key})
            .await
    }

    async fn open(&self, share: &GuildShareId) -> Result<Option<GuildLaunchUse>, GuildShareError> {
        self.one(doc! {"share_id":share.as_str(),"open":true}).await
    }

    async fn refuse(&self, refused: &GuildLaunchUse) -> Result<GuildLaunchUse, GuildShareError> {
        if refused.state != GuildLaunchUseState::Refused {
            return Err(GuildShareError::Unavailable);
        }
        if refused.bare_refusal() {
            // A key that has its answer keeps it and costs no room.
            let answered = self.for_key(&refused.share_id, &refused.use_key).await?;
            if let Some(answered) = answered {
                return Ok(answered);
            }
            self.make_room(refused).await?;
        }
        match self.records.insert_one(UseRecord::new(refused)?).await {
            Ok(_) => Ok(refused.clone()),
            // The key already has its answer.
            Err(error) if crate::store::sandbox_mongo::is_duplicate_key(&error) => self
                .for_key(&refused.share_id, &refused.use_key)
                .await?
                .ok_or(GuildShareError::Unavailable),
            Err(error) => Err(unavailable(error)),
        }
    }

    async fn settle(&self, settled: &GuildLaunchUse) -> Result<(), GuildShareError> {
        if settled.state.open() {
            return Err(GuildShareError::Unavailable);
        }
        self.records
            .replace_one(
                doc! {"_id":settled.use_id.as_str(),"open":true},
                UseRecord::new(settled)?,
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn list(
        &self,
        grant: &GuildLaunchGrantId,
        after: Option<&GuildLaunchUseId>,
        limit: usize,
    ) -> Result<Vec<GuildLaunchUse>, GuildShareError> {
        let mut filter = doc! {"grant_id":grant.as_str()};
        if let Some(after) = after {
            filter.insert("_id", doc! {"$gt":after.as_str()});
        }
        let mut cursor = self
            .records
            .find(filter)
            .sort(doc! {"_id":1})
            .limit(i64::try_from(limit).map_err(|_| GuildShareError::Unavailable)?)
            .await
            .map_err(unavailable)?;
        let mut uses = Vec::new();
        while let Some(record) = cursor.try_next().await.map_err(unavailable)? {
            uses.push(record.decode()?);
        }
        Ok(uses)
    }
}
