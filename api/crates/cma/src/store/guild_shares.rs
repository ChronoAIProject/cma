//! Majority-durable Guild share records. A change replaces the document on
//! its version and ends the share's launch grant in one transaction; the
//! unique lineage index arbitrates concurrent writers.
use futures_util::TryStreamExt;
use layer2_core::{
    guild_shares::{GuildShare, GuildShareError, GuildShareId, GuildShareState, GuildShareStore},
    AgentId, SubjectId,
};
use mongodb::{
    bson::{deserialize_from_document, doc, Document},
    ClientSession, Collection, Database,
};
use serde::{Deserialize, Serialize};

use super::{
    durability::majority_collection,
    guild_launch::{self, MongoGuildLaunchGrantStore, MongoGuildLaunchUseStore},
    sandbox_mongo::{
        commit_transaction, is_transient, start_transaction, transient_retry_delay, CommitOutcome,
        MongoSandboxStore, TRANSACTION_ATTEMPTS,
    },
    transaction_terminal::GuardedTerminal as _,
};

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

/// Whether this version reads the record as it is stored.
fn readable(row: Document) -> bool {
    deserialize_from_document::<Record>(row).is_ok_and(|record| record.decode().is_ok())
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

/// The share as a transaction of the command store sees it.
pub(super) async fn read_in(
    database: &Database,
    id: &GuildShareId,
    session: &mut ClientSession,
) -> mongodb::error::Result<Option<Result<GuildShare, GuildShareError>>> {
    Ok(majority_collection::<Record>(database, COLLECTION)
        .find_one(doc! {"_id": id.as_str()})
        .session(session)
        .await?
        .map(Record::decode))
}

pub(crate) struct MongoGuildShareStore {
    database: Database,
    records: Collection<Record>,
}

impl MongoGuildShareStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            database: database.clone(),
            records: majority_collection(database, COLLECTION),
        }
    }

    /// Whether the share was still at the version the filter names.
    async fn replace_in(
        &self,
        session: &mut ClientSession,
        filter: &Document,
        next: &Record,
    ) -> mongodb::error::Result<bool> {
        let replaced = self
            .records
            .replace_one(filter.clone(), next)
            .session(&mut *session)
            .await?;
        if replaced.matched_count != 1 {
            return Ok(false);
        }
        // A grant is bound to one share version, and this write ends that version.
        guild_launch::end_for_share(&self.database, &GuildShareId(next.id.clone()), session)
            .await?;
        Ok(true)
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
        let filter = doc! {
            "_id": share.share_id.as_str(),
            "owner": share.owner.as_str(),
            "mapping_version": version(expected_version)?,
            "document_schema_version": SCHEMA_VERSION,
        };
        let next = Record::new(share)?;
        // A writer that loses to a concurrent one is aborted by MongoDB and
        // reads again; it then finds the version gone.
        for attempt in 0..TRANSACTION_ATTEMPTS {
            tokio::time::sleep(transient_retry_delay(attempt)).await;
            let client = self.database.client();
            let mut session = client.start_session().await.map_err(read_error)?;
            match start_transaction(&mut session).await {
                Ok(()) => {}
                Err(error) if is_transient(&error) => continue,
                Err(error) => return Err(read_error(error)),
            }
            match self.replace_in(&mut session, &filter, &next).await {
                Ok(true) => match commit_transaction(&mut session).await {
                    CommitOutcome::Committed => return Ok(()),
                    CommitOutcome::Retry(_) => {}
                    // The outcome is unknown: report that, never a guess.
                    CommitOutcome::Unknown(_) | CommitOutcome::Failed(_) => {
                        return Err(GuildShareError::Unavailable);
                    }
                },
                Ok(false) => {
                    let _ = session.abort_guarded().await;
                    return Err(GuildShareError::VersionConflict);
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    if !is_transient(&error) {
                        return Err(write_error(error));
                    }
                }
            }
        }
        Err(GuildShareError::Unavailable)
    }

    async fn unreadable(&self, id: &GuildShareId) -> Result<bool, GuildShareError> {
        // Read as stored: a typed read of such a record fails like a
        // store that is out of reach.
        let stored = self.records.clone_with_type::<Document>();
        let row = stored.find_one(doc! {"_id": id.as_str()}).await;
        Ok(row.map_err(read_error)?.is_some_and(|row| !readable(row)))
    }
}

const ACTIONS: [&str; 5] = ["find", "insert", "update", "remove", "listIndexes"];

/// Shares, everything a change to one of them writes, and what the rounds
/// that end launch grants read and write.
fn collections() -> impl Iterator<Item = &'static str> {
    std::iter::once(COLLECTION)
        .chain(guild_launch::COLLECTIONS)
        .chain(std::iter::once(guild_launch::MARKS))
}

fn authorized(status: &Document, database: &str) -> Result<(), &'static str> {
    let privileges: Vec<_> = collections()
        .map(|collection| {
            doc! {"resource":{"db":database,"collection":collection},"actions":ACTIONS.to_vec()}
        })
        .collect();
    let required = doc! {"privileges":privileges};
    cma_service_auth::mongodb_authority::verify_shared_schema(status, database, &required)
        .map_err(|_| "guild share authority is incomplete")
}

/// Every schema step has completed and this credential can use every
/// collection they created. That includes what is recorded against the uses
/// of launch grants, whether or not launches are switched on: work that
/// began under a grant is stopped, and its approvals are answered, by
/// reading those records.
pub(super) async fn ready(database: &Database) -> Result<(), &'static str> {
    if !super::migrations::guild_shares::inspect(database)
        .await?
        .is_empty()
    {
        return Err("guild share schema must be migrated");
    }
    if !super::migrations::guild_launch::inspect(database)
        .await?
        .is_empty()
    {
        return Err("guild launch schema must be migrated");
    }
    if !super::migrations::guild_launch_marks::inspect(database)
        .await?
        .is_empty()
    {
        return Err("guild launch mark schema must be migrated");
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

    pub(crate) fn guild_launch_grants(&self) -> MongoGuildLaunchGrantStore {
        MongoGuildLaunchGrantStore::handles(&self.guild_share_database())
    }

    pub(crate) fn guild_launch_uses(&self) -> MongoGuildLaunchUseStore {
        MongoGuildLaunchUseStore::handles(&self.guild_share_database())
    }

    pub(crate) fn guild_launch_marks(&self) -> guild_launch::MongoGuildLaunchMarkStore {
        guild_launch::MongoGuildLaunchMarkStore::handles(&self.guild_share_database())
    }

    pub(crate) fn guild_launch_ending(&self) -> guild_launch::MongoGuildLaunchEndingStore {
        guild_launch::MongoGuildLaunchEndingStore::handles(&self.guild_share_database())
    }

    /// The limits a start under a launch grant is counted against. Unset,
    /// no start is taken.
    pub(crate) fn with_guild_launch(
        mut self,
        policy: cma_trigger::guild_shares::launch::GuildLaunchPolicy,
    ) -> Self {
        self.guild_launch = policy;
        self
    }

    pub(super) fn guild_share_database(&self) -> Database {
        self.client.database(&self.agents.namespace().db)
    }
}

#[cfg(test)]
#[path = "guild_shares_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "guild_shares_tests.rs"]
mod tests;
