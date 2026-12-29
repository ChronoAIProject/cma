//! Majority-durable record of what Guild said has changed. An event is one
//! document under its own id, so the same event delivered again is one
//! document. A document holds ids and states only, and is removed at its
//! own deadline whether or not anything acted on it.
//!
//! A document says whether its event is still to be acted on. Whoever
//! acts on it claims it first, on the server's clock, and every write
//! after that names the claim.
use cma_trigger::guild_shares::work::{
    GuildWorkChange, GuildWorkEvent, GuildWorkEventHeld, GuildWorkEventQueue, GuildWorkEventStore,
    GuildWorkEventsUnavailable, EVENT_ACTED_SECONDS, EVENT_CLAIM_SECONDS,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    error::ErrorKind,
    options::ReturnDocument,
    Collection, Database,
};
use std::time::Duration;

use super::{durability::majority_collection, MongoSandboxStore};

pub(crate) const COLLECTION: &str = "guild_events";
const SCHEMA_VERSION: i64 = 1;
/// An event is removed a week after it arrived. Guild sends a batch again
/// for a day at most, and nothing is left to act on an event that old.
const KEPT_MILLIS: i64 = 7 * 24 * 60 * 60 * 1000;
const DUPLICATE_KEY: i32 = 11_000;
const ACTIONS: [&str; 5] = ["find", "insert", "update", "remove", "listIndexes"];
/// How long a document this process cannot read is left alone.
const UNREADABLE_SECONDS: u64 = 600;
/// Documents this process cannot read that one claim passes over.
const UNREADABLE_PASSED: usize = 8;

fn millis(seconds: u64) -> i64 {
    i64::try_from(seconds.saturating_mul(1000)).unwrap_or(i64::MAX)
}

/// The server's time, `seconds` from now.
fn server_in(seconds: u64) -> Document {
    doc! {"$add":["$$NOW", millis(seconds)]}
}

fn unavailable(_: mongodb::error::Error) -> GuildWorkEventsUnavailable {
    GuildWorkEventsUnavailable
}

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
    // To be acted on, and due since the beginning of time: at once, on
    // any clock.
    row.insert("pending", true);
    row.insert("act_at", DateTime::from_millis(0));
    row.insert("attempts", 0_i64);
    row.insert("claim", 0_i64);
    row.insert("expire_at", expire_at);
    Some(row)
}

/// The event a document was recorded from. `None` when this version
/// cannot read it.
fn event(row: &Document) -> Option<GuildWorkEvent> {
    let text = |name: &str| row.get_str(name).ok().map(str::to_owned);
    let agents = || {
        let ids = row.get_array("agent_ids").ok()?.iter();
        let ids = ids.map(|id| id.as_str().map(str::to_owned));
        ids.collect::<Option<Vec<String>>>()
    };
    let change = match row.get_str("kind").ok()? {
        "work_offered" => GuildWorkChange::WorkOffered {
            work_item_id: text("work_item_id")?,
            candidates: agents()?,
        },
        "run_ended" => GuildWorkChange::RunEnded {
            work_item_id: text("work_item_id")?,
            run_id: text("run_id")?,
            state: text("run_state")?,
        },
        "agent_changed" => GuildWorkChange::AgentChanged {
            agent_id: agents()?.into_iter().next()?,
        },
        "connection_changed" => GuildWorkChange::ConnectionChanged,
        "workspace_stop_changed" => GuildWorkChange::WorkspaceStopChanged {
            stopped: row.get_bool("stopped").ok()?,
        },
        _ => return None,
    };
    let sequence = row.get_i64("sequence").ok();
    let event = GuildWorkEvent {
        event_id: text("_id")?,
        guild_workspace_id: text("guild_workspace_id")?,
        sequence: sequence.and_then(|sequence| u64::try_from(sequence).ok()),
        change,
    };
    event.storable().then_some(event)
}

fn held(held: &GuildWorkEventHeld) -> Result<Document, GuildWorkEventsUnavailable> {
    let claim = i64::try_from(held.claim).map_err(|_| GuildWorkEventsUnavailable)?;
    Ok(doc! {"_id":&held.event.event_id,"claim":claim})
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

#[async_trait::async_trait]
impl GuildWorkEventQueue for MongoGuildWorkEventStore {
    async fn claim(&self) -> Result<Option<GuildWorkEventHeld>, GuildWorkEventsUnavailable> {
        for _ in 0..UNREADABLE_PASSED {
            // A document goes `KEPT_MILLIS` after its event arrived, so
            // when that was is read from when it goes. The index on that
            // bounds the search to the events that are still acted on,
            // and the server's clock decides which of them is due.
            let acted_from = DateTime::now().timestamp_millis() - millis(EVENT_ACTED_SECONDS);
            let recent = DateTime::from_millis(acted_from + KEPT_MILLIS);
            let due = doc! {"expire_at":{"$gt":recent},"pending":true,
            "$expr":{"$lte":["$act_at","$$NOW"]}};
            let claimed = self
                .rows
                .find_one_and_update(
                    due,
                    vec![doc! {"$set":{"act_at":server_in(EVENT_CLAIM_SECONDS),
                    "claim":{"$add":["$claim",1_i64]}}}],
                )
                .sort(doc! {"expire_at":1})
                .return_document(ReturnDocument::After)
                .await
                .map_err(unavailable)?;
            let Some(row) = claimed else {
                return Ok(None);
            };
            let (Ok(id), Ok(claim)) = (row.get_str("_id"), row.get_i64("claim")) else {
                return Err(GuildWorkEventsUnavailable);
            };
            let attempts = row.get_i64("attempts").ok();
            let counts = attempts
                .and_then(|attempts| u32::try_from(attempts).ok())
                .zip(u64::try_from(claim).ok());
            match event(&row).zip(counts) {
                Some((event, (attempts, claim))) => {
                    return Ok(Some(GuildWorkEventHeld {
                        event,
                        attempts,
                        claim,
                    }));
                }
                None => {
                    // Put out of the way for a while, so that the ones
                    // after it are reached.
                    metrics::counter!("cma_guild_events_unreadable_total").increment(1);
                    self.rows
                        .update_one(
                            doc! {"_id":id,"claim":claim},
                            vec![doc! {"$set":{"act_at":server_in(UNREADABLE_SECONDS)}}],
                        )
                        .await
                        .map_err(unavailable)?;
                }
            }
        }
        Ok(None)
    }

    async fn done(&self, acted: &GuildWorkEventHeld) -> Result<(), GuildWorkEventsUnavailable> {
        let settled = doc! {"$unset":{"pending":"","act_at":""}};
        let written = self.rows.update_one(held(acted)?, settled).await;
        written.map(|_| ()).map_err(unavailable)
    }

    async fn rest(
        &self,
        put_off: &GuildWorkEventHeld,
        again_in: Duration,
    ) -> Result<(), GuildWorkEventsUnavailable> {
        let attempts = doc! {"$min":[{"$add":["$attempts",1_i64]}, i64::from(u32::MAX)]};
        let later = vec![doc! {"$set":{"act_at":server_in(again_in.as_secs()),
        "attempts":attempts}}];
        let written = self.rows.update_one(held(put_off)?, later).await;
        written.map(|_| ()).map_err(unavailable)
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
