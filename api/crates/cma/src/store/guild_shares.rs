//! Majority-durable Guild share records. Every change is one conditional
//! write to one document; the unique lineage index arbitrates concurrent ones.
use futures_util::TryStreamExt;
use layer2_core::{
    guild_shares::{GuildShare, GuildShareError, GuildShareId, GuildShareState, GuildShareStore},
    AgentId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    Collection, Database,
};
use serde::{Deserialize, Serialize};

use super::{durability::majority_collection, sandbox_mongo::MongoSandboxStore};

pub(crate) const COLLECTION: &str = "guild_shares";
const SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    owner: String,
    guild_workspace_id: String,
    current_agent_id: String,
    agent_lineage: Vec<String>,
    state: GuildShareState,
    mapping_version: i64,
    created_at: String,
    updated_at: String,
}

impl Record {
    fn new(share: &GuildShare) -> Result<Self, GuildShareError> {
        share.validate()?;
        Ok(Self {
            id: share.share_id.to_string(),
            document_schema_version: SCHEMA_VERSION,
            owner: share.owner.to_string(),
            guild_workspace_id: share.guild_workspace_id.clone(),
            current_agent_id: share.current_agent_id.to_string(),
            agent_lineage: share.agent_lineage.iter().map(AgentId::to_string).collect(),
            state: share.state,
            mapping_version: version(share.mapping_version)?,
            created_at: share.created_at.clone(),
            updated_at: share.updated_at.clone(),
        })
    }

    fn decode(self) -> Result<GuildShare, GuildShareError> {
        if self.document_schema_version != SCHEMA_VERSION {
            return Err(GuildShareError::Unavailable);
        }
        let share = GuildShare {
            share_id: GuildShareId(self.id),
            owner: SubjectId::new(self.owner),
            guild_workspace_id: self.guild_workspace_id,
            current_agent_id: AgentId(self.current_agent_id),
            agent_lineage: self.agent_lineage.into_iter().map(AgentId).collect(),
            state: self.state,
            mapping_version: u64::try_from(self.mapping_version)
                .map_err(|_| GuildShareError::Unavailable)?,
            created_at: self.created_at,
            updated_at: self.updated_at,
        };
        share.validate().map_err(|_| GuildShareError::Unavailable)?;
        Ok(share)
    }
}

fn version(value: u64) -> Result<i64, GuildShareError> {
    i64::try_from(value).map_err(|_| GuildShareError::Unavailable)
}

fn read_error(_: mongodb::error::Error) -> GuildShareError {
    GuildShareError::Unavailable
}

fn write_error(error: mongodb::error::Error) -> GuildShareError {
    if super::sandbox_mongo::is_duplicate_key(&error) {
        GuildShareError::AgentAlreadyShared
    } else {
        GuildShareError::Unavailable
    }
}

pub(crate) struct MongoGuildShareStore {
    records: Collection<Record>,
}

impl MongoGuildShareStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            records: majority_collection(database, COLLECTION),
        }
    }
}

#[async_trait::async_trait]
impl GuildShareStore for MongoGuildShareStore {
    async fn insert(&self, share: &GuildShare) -> Result<(), GuildShareError> {
        self.records
            .insert_one(Record::new(share)?)
            .await
            .map(|_| ())
            .map_err(write_error)
    }

    async fn get(&self, id: &GuildShareId) -> Result<Option<GuildShare>, GuildShareError> {
        self.records
            .find_one(doc! {"_id": id.as_str()})
            .await
            .map_err(read_error)?
            .map(Record::decode)
            .transpose()
    }

    async fn for_agent(
        &self,
        owner: &SubjectId,
        guild_workspace_id: &str,
        agent: &AgentId,
    ) -> Result<Option<GuildShare>, GuildShareError> {
        self.records
            .find_one(doc! {
                "owner": owner.as_str(),
                "guild_workspace_id": guild_workspace_id,
                "agent_lineage": agent.as_str(),
            })
            .await
            .map_err(read_error)?
            .map(Record::decode)
            .transpose()
    }

    async fn list(
        &self,
        owner: &SubjectId,
        after: Option<&GuildShareId>,
        limit: usize,
    ) -> Result<Vec<GuildShare>, GuildShareError> {
        let mut filter = doc! {"owner": owner.as_str()};
        if let Some(after) = after {
            filter.insert("_id", doc! {"$gt": after.as_str()});
        }
        let mut cursor = self
            .records
            .find(filter)
            .sort(doc! {"_id": 1})
            .limit(i64::try_from(limit).map_err(|_| GuildShareError::Unavailable)?)
            .await
            .map_err(read_error)?;
        let mut shares = Vec::new();
        while let Some(record) = cursor.try_next().await.map_err(read_error)? {
            shares.push(record.decode()?);
        }
        Ok(shares)
    }

    async fn replace(
        &self,
        expected_version: u64,
        share: &GuildShare,
    ) -> Result<(), GuildShareError> {
        let result = self
            .records
            .replace_one(
                doc! {
                    "_id": share.share_id.as_str(),
                    "owner": share.owner.as_str(),
                    "mapping_version": version(expected_version)?,
                    "document_schema_version": SCHEMA_VERSION,
                },
                Record::new(share)?,
            )
            .await
            .map_err(write_error)?;
        if result.matched_count == 1 {
            Ok(())
        } else {
            Err(GuildShareError::VersionConflict)
        }
    }
}

const ACTIONS: [&str; 5] = ["find", "insert", "update", "remove", "listIndexes"];

fn authorized(status: &Document, database: &str) -> Result<(), &'static str> {
    let required = doc! {"privileges":[{"resource":{"db":database,"collection":COLLECTION},
    "actions":ACTIONS.to_vec()}]};
    cma_service_auth::mongodb_authority::verify_shared_schema(status, database, &required)
        .map_err(|_| "guild share authority is incomplete")
}

/// The schema step has completed and this credential can use the collection.
async fn ready(database: &Database) -> Result<(), &'static str> {
    if !super::migrations::guild_shares::inspect(database)
        .await?
        .is_empty()
    {
        return Err("guild share schema must be migrated");
    }
    let status = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| "guild share authority unavailable")?;
    authorized(&status, database.name())
}

impl MongoSandboxStore {
    /// With the switch on, refuse to serve before Guild shares are usable.
    pub(crate) async fn require_guild_shares(&self, enabled: bool) -> Result<(), &'static str> {
        if enabled {
            ready(&self.guild_share_database()).await?;
        }
        Ok(())
    }

    pub(crate) fn guild_shares(&self) -> MongoGuildShareStore {
        MongoGuildShareStore::handles(&self.guild_share_database())
    }

    fn guild_share_database(&self) -> Database {
        self.client.database(&self.agents.namespace().db)
    }
}

#[cfg(test)]
#[path = "guild_shares_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "guild_shares_tests.rs"]
mod tests;
