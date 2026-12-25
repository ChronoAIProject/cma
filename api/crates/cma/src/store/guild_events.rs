//! Majority-durable record of what Guild said has changed. An event is one
//! document under its own id, so the same event delivered again is one
//! document. A document holds ids and states only, and is removed at its
//! own deadline whether or not anything acted on it.
use layer2_core::guild_shares::work::{
    GuildWorkChange, GuildWorkEvent, GuildWorkEventStore, GuildWorkEventsUnavailable,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    error::ErrorKind,
    Collection, Database,
};

use super::{durability::majority_collection, MongoSandboxStore};

pub(crate) const COLLECTION: &str = "guild_events";
const SCHEMA_VERSION: i64 = 1;
/// An event is removed a week after it arrived. Guild sends a batch again
/// for a day at most, and nothing is left to act on an event that old.
const KEPT_MILLIS: i64 = 7 * 24 * 60 * 60 * 1000;
const DUPLICATE_KEY: i32 = 11_000;
const ACTIONS: [&str; 5] = ["find", "insert", "update", "remove", "listIndexes"];

/// The document an event is first recorded as. `None` when it cannot be
/// kept.
fn document(event: &GuildWorkEvent, expire_at: DateTime) -> Option<Document> {
    if !event.storable() {
        return None;
    }
    let mut row = doc! {
        "_id": &event.event_id,
        "document_schema_version": SCHEMA_VERSION,
        "kind": event.change.kind(),
        "guild_workspace_id": &event.guild_workspace_id,
    };
    if let Some(sequence) = event.sequence {
        // A place too large to store is left out, as one never given.
        if let Ok(sequence) = i64::try_from(sequence) {
            row.insert("sequence", sequence);
        }
    }
    match &event.change {
        GuildWorkChange::WorkOffered {
            work_item_id,
            candidates,
        } => {
            row.insert("work_item_id", work_item_id);
            row.insert("agent_ids", candidates.clone());
        }
        GuildWorkChange::RunEnded {
            work_item_id,
            run_id,
            state,
        } => {
            row.insert("work_item_id", work_item_id);
            row.insert("run_id", run_id);
            row.insert("run_state", state);
        }
        GuildWorkChange::AgentChanged { agent_id } => {
            row.insert("agent_ids", vec![agent_id.clone()]);
        }
        GuildWorkChange::ConnectionChanged => {}
        GuildWorkChange::WorkspaceStopChanged { stopped } => {
            row.insert("stopped", *stopped);
        }
    }
    row.insert("expire_at", expire_at);
    Some(row)
}

pub(crate) struct MongoGuildWorkEventStore {
    rows: Collection<Document>,
}

impl MongoGuildWorkEventStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            rows: majority_collection(database, COLLECTION),
        }
    }

    /// Whether every one of `ids` is recorded where a majority has it.
    async fn durable(&self, ids: &[&str]) -> Result<bool, GuildWorkEventsUnavailable> {
        let found = self
            .rows
            .count_documents(doc! {"_id":{"$in":ids.to_vec()}})
            .await
            .map_err(|_| GuildWorkEventsUnavailable)?;
        Ok(usize::try_from(found).is_ok_and(|found| found == ids.len()))
    }
}

/// How many documents an unordered insert left out because their ids were
/// recorded already. `None` when anything else went wrong, or when a
/// majority did not acknowledge what was written.
fn repeated(error: &mongodb::error::Error) -> Option<usize> {
    let ErrorKind::InsertMany(failure) = error.kind.as_ref() else {
        return None;
    };
    let refused = failure.write_errors.as_ref()?;
    let duplicates = refused.iter().all(|error| error.code == DUPLICATE_KEY);
    (failure.write_concern_error.is_none() && duplicates && !refused.is_empty())
        .then_some(refused.len())
}

#[async_trait::async_trait]
impl GuildWorkEventStore for MongoGuildWorkEventStore {
    async fn record(&self, events: &[GuildWorkEvent]) -> Result<usize, GuildWorkEventsUnavailable> {
        // One document for each id: an id named twice in one batch is one
        // event.
        let mut ids: Vec<&str> = Vec::with_capacity(events.len());
        let mut rows = Vec::with_capacity(events.len());
        let expire_at = DateTime::from_millis(DateTime::now().timestamp_millis() + KEPT_MILLIS);
        for event in events {
            let row = document(event, expire_at).ok_or(GuildWorkEventsUnavailable)?;
            if !ids.contains(&event.event_id.as_str()) {
                ids.push(&event.event_id);
                rows.push(row);
            }
        }
        if rows.is_empty() {
            return Ok(0);
        }
        match self.rows.insert_many(rows).ordered(false).await {
            Ok(_) => Ok(ids.len()),
            Err(error) => {
                let repeated = repeated(&error).ok_or(GuildWorkEventsUnavailable)?;
                // What was there already may have been written a moment
                // ago by a delivery that was never acknowledged. It counts
                // only once a majority has it too.
                if !self.durable(&ids).await? {
                    return Err(GuildWorkEventsUnavailable);
                }
                Ok(ids.len().saturating_sub(repeated))
            }
        }
    }
}

fn authorized(status: &Document, database: &str) -> Result<(), &'static str> {
    let required = doc! {"privileges":[
    {"resource":{"db":database,"collection":COLLECTION},"actions":ACTIONS.to_vec()}]};
    cma_service_auth::mongodb_authority::verify_shared_schema(status, database, &required)
        .map_err(|_| "guild event authority is incomplete")
}

/// The schema step has completed and this credential can use what it
/// created.
pub(super) async fn ready(database: &Database) -> Result<(), &'static str> {
    if !super::migrations::guild_events::inspect(database)
        .await?
        .is_empty()
    {
        return Err("guild event schema must be migrated");
    }
    let status = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| "guild event authority unavailable")?;
    authorized(&status, database.name())
}

impl MongoSandboxStore {
    /// With the switch on, refuse to serve before events can be recorded:
    /// one that is acknowledged and not kept is never sent again.
    pub(crate) async fn require_guild_events(&self, enabled: bool) -> Result<(), &'static str> {
        if enabled {
            ready(&self.guild_share_database()).await?;
        }
        Ok(())
    }

    pub(crate) fn guild_work_events(&self) -> MongoGuildWorkEventStore {
        MongoGuildWorkEventStore::handles(&self.guild_share_database())
    }
}

#[cfg(test)]
#[path = "guild_events_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "guild_events_tests.rs"]
mod tests;
