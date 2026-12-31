//! Majority-durable record of work that waits until its Agent's owner has
//! answered a request for access, and how such requests stand.
//!
//! A wait lives beside the work shares hold, under the workspace's id for
//! the attempt that ended with it, so its share can take other work
//! meanwhile. It holds ids and times.
//!
//! A process that does not know waits still takes one up as held work,
//! cannot read it, and leaves it for ten minutes. That costs time and
//! nothing else: see `FIRST_CLAIM`.
use cma_trigger::guild_shares::{
    launch::GuildLaunchUse,
    work::{
        work_event_text, GuildAccessAsked, GuildAccessRequests, GuildAccessStanding, GuildWait,
        GuildWaitOpening, GuildWaitStore, WAIT_CLAIM_SECONDS,
    },
    GuildShareError, GuildShareId, GuildShareStore,
};
use cma_trigger::rules::{guild_access_made_by, guild_access_named, guild_access_told};
use futures_util::TryStreamExt;
use layer2_core::{seconds_from_rfc3339, AgentId};
use mongodb::{
    bson::{deserialize_from_document, doc, DateTime, Document},
    options::ReturnDocument,
    Collection, Database,
};
use serde::Deserialize;
use std::time::Duration;

use super::{
    agent_access_requests::{read, AgentAccessPhase, AgentAccessRecord, AgentAccessScopeMode},
    durability::majority_collection,
    guild_runs::{
        at, millis, seconds, server_in, unavailable, CLOCK_SLACK_MILLIS, COLLECTION, WAITING,
    },
    MongoSandboxStore,
};

const SCHEMA_VERSION: i64 = 1;
/// What a wait's claims are counted from. Held work that was never claimed
/// gets its first times from whoever claims it, and a process that takes a
/// wait for held work would write them here.
const FIRST_CLAIM: i64 = 1;

#[derive(Deserialize)]
struct Record {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    phase: String,
    share_id: String,
    guild_workspace_id: String,
    agent_ref: String,
    work_item_id: String,
    run_id: String,
    requests: Vec<String>,
    until: DateTime,
    refusals: i64,
    claim: i64,
    #[serde(rename = "due_at")]
    _due_at: DateTime,
    lease_until: DateTime,
}

fn id(run_id: &str) -> String {
    format!("wait:{run_id}")
}

impl Record {
    fn decode(self) -> Option<GuildWait> {
        if self.document_schema_version != SCHEMA_VERSION
            || self.phase != WAITING
            || self.id != id(&self.run_id)
            || !guild_access_named(self.requests.len())
        {
            return None;
        }
        let claimed_at = self.lease_until.timestamp_millis() - millis(WAIT_CLAIM_SECONDS);
        Some(GuildWait {
            work: GuildWaitOpening {
                share_id: GuildShareId(self.share_id),
                guild_workspace_id: self.guild_workspace_id,
                agent_ref: self.agent_ref,
                work_item_id: self.work_item_id,
                run_id: self.run_id,
                requests: self.requests,
            },
            now: seconds(DateTime::from_millis(claimed_at.max(0)))?,
            until: seconds(self.until)?,
            refusals: u32::try_from(self.refusals).ok()?,
            claim: u64::try_from(self.claim).ok()?,
        })
    }
}

/// A new wait, over at `until`. It has no `expire_at`, at which held work
/// is removed: nothing but this record makes the workspace let the work
/// go on.
fn opened(work: &GuildWaitOpening, until: u64) -> Document {
    let at_once = DateTime::from_millis(0);
    doc! {"document_schema_version":SCHEMA_VERSION,"phase":WAITING,
    "share_id":work.share_id.as_str(),"guild_workspace_id":&work.guild_workspace_id,
    "agent_ref":&work.agent_ref,"work_item_id":&work.work_item_id,"run_id":&work.run_id,
    "requests":&work.requests,"until":at(until),"refusals":0_i64,
    "claim":FIRST_CLAIM,"due_at":at_once,"lease_until":at_once}
}

fn held(claimed: &GuildWait) -> Result<Document, GuildShareError> {
    let claim = i64::try_from(claimed.claim).map_err(|_| GuildShareError::Unavailable)?;
    Ok(doc! {"_id":id(&claimed.work.run_id),"phase":WAITING,"claim":claim})
}

pub(crate) struct MongoGuildWaitStore {
    rows: Collection<Document>,
}

impl MongoGuildWaitStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            rows: majority_collection(database, COLLECTION),
        }
    }
}

#[async_trait::async_trait]
impl GuildWaitStore for MongoGuildWaitStore {
    async fn open(&self, work: &GuildWaitOpening, until: u64) -> Result<(), GuildShareError> {
        if !work_event_text(&work.run_id) || !guild_access_named(work.requests.len()) {
            return Err(GuildShareError::Unavailable);
        }
        self.rows
            .update_one(
                doc! {"_id":id(&work.run_id)},
                doc! {"$setOnInsert":opened(work, until)},
            )
            .upsert(true)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn of(
        &self,
        share: &GuildShareId,
        runs: &[String],
    ) -> Result<Option<GuildWait>, GuildShareError> {
        if runs.is_empty() {
            return Ok(None);
        }
        let ids: Vec<_> = runs.iter().map(|run| id(run)).collect();
        let row = self
            .rows
            .find_one(doc! {"_id":{"$in":ids},"phase":WAITING,"share_id":share.as_str()})
            .sort(doc! {"until":-1})
            .await
            .map_err(unavailable)?;
        let Some(row) = row else {
            return Ok(None);
        };
        // This process's clock is near enough for a time so far off.
        let record = deserialize_from_document::<Record>(row).ok();
        let wait = record.and_then(Record::decode);
        let mut wait = wait.ok_or(GuildShareError::Unavailable)?;
        wait.now = seconds(DateTime::now()).ok_or(GuildShareError::Unavailable)?;
        Ok(Some(wait))
    }

    async fn claim(&self) -> Result<Option<GuildWait>, GuildShareError> {
        // The index bounds the search by this process's clock, and the
        // server's clock decides.
        let soon = DateTime::from_millis(DateTime::now().timestamp_millis() + CLOCK_SLACK_MILLIS);
        let due = doc! {"phase":WAITING,"due_at":{"$lte":soon},"$expr":{"$and":[
        {"$lte":["$due_at","$$NOW"]},{"$lte":["$lease_until","$$NOW"]}]}};
        let claimed = self
            .rows
            .find_one_and_update(
                due,
                vec![doc! {"$set":{"lease_until":server_in(WAIT_CLAIM_SECONDS),
                "claim":{"$add":["$claim",1_i64]}}}],
            )
            .sort(doc! {"due_at":1})
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?;
        // One that cannot be read stays claimed and is passed over until
        // the claim ends.
        claimed
            .map(|row| {
                let record = deserialize_from_document::<Record>(row).ok();
                let record = record.and_then(Record::decode);
                record.ok_or(GuildShareError::Unavailable)
            })
            .transpose()
    }

    async fn rest(
        &self,
        claimed: &GuildWait,
        again_in: Duration,
        refused: bool,
    ) -> Result<(), GuildShareError> {
        let mut set = doc! {"lease_until":"$$NOW","due_at":server_in(again_in.as_secs())};
        if refused {
            set.insert("refusals", doc! {"$add":["$refusals",1_i64]});
        }
        self.rows
            .update_one(held(claimed)?, vec![doc! {"$set":set}])
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn close(&self, claimed: &GuildWait) -> Result<(), GuildShareError> {
        self.rows
            .delete_one(held(claimed)?)
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}

/// How `record` stands for work, and whether the turn that began at
/// `turn` was told. Only an approval is ever told to a running turn, and
/// the record names the turn it was told to.
fn standing(record: AgentAccessRecord, turn: Option<u64>) -> Option<GuildAccessAsked> {
    let asked_at = seconds_from_rfc3339(&record.created_at)?;
    let standing = match record.phase {
        AgentAccessPhase::Succeeded => GuildAccessStanding::Granted,
        AgentAccessPhase::Denied => GuildAccessStanding::Denied,
        // The new key arrived, and only the notice of it did not.
        AgentAccessPhase::Failed if record.progress.delivered_credential.is_some() => {
            GuildAccessStanding::Granted
        }
        AgentAccessPhase::Failed if record.decision.is_none() => GuildAccessStanding::Expired,
        AgentAccessPhase::Failed => GuildAccessStanding::Failed,
        _ => GuildAccessStanding::Open,
    };
    let steered = record.progress.notification_intent.as_ref();
    let steered = steered.and_then(|intent| intent.target_turn);
    Some(GuildAccessAsked {
        asked_at,
        told: guild_access_told(record.phase == AgentAccessPhase::Succeeded, steered, turn),
        id: record.id,
        services: record.proposal.services,
        standing,
    })
}

/// Whether the turn that began at `turn`, for work admitted and settled
/// at the two `times`, made the request. One the owner made for the Agent
/// names no conversation. `None` when a time cannot be read.
fn made_by(record: &AgentAccessRecord, turn: u64, times: (&str, &str)) -> Option<bool> {
    let additive = record.scope_mode == AgentAccessScopeMode::Additive;
    let made = seconds_from_rfc3339(&record.created_at)?;
    let times = (
        seconds_from_rfc3339(times.0)?,
        seconds_from_rfc3339(times.1)?,
    );
    Some(guild_access_made_by(
        additive,
        record.conversation_sequence,
        turn,
        made,
        times,
    ))
}

impl MongoSandboxStore {
    pub(crate) fn guild_waits(&self) -> MongoGuildWaitStore {
        MongoGuildWaitStore::handles(&self.guild_share_database())
    }

    /// Every request that `only` names, read to the last one: a request
    /// that is left out would count as one that was never made.
    async fn access_records(
        &self,
        agent: &AgentId,
        only: Document,
    ) -> Result<Vec<AgentAccessRecord>, GuildShareError> {
        let mut filter = doc! {"record.requester.agent_id":agent.as_str()};
        filter.extend(only);
        let rows = self
            .agent_access_requests
            .find(filter)
            .sort(doc! {"record.created_at":-1});
        let rows: Vec<Document> = rows
            .await
            .map_err(unavailable)?
            .try_collect()
            .await
            .map_err(unavailable)?;
        let records = rows.iter().map(read).collect::<Result<_, _>>();
        records.map_err(|_| GuildShareError::Unavailable)
    }
}

#[async_trait::async_trait]
impl GuildAccessRequests for MongoSandboxStore {
    async fn asked(&self, used: &GuildLaunchUse) -> Result<Vec<GuildAccessAsked>, GuildShareError> {
        let Some(turn) = used.turn_sequence else {
            return Ok(Vec::new());
        };
        // Times are written the same way everywhere, so they sort as text.
        // The mode is not stored for a request that adds access.
        // A turn at work has no end yet, and made all that came since.
        let mut created = doc! {"$gte":&used.admitted_at};
        if let Some(settled) = &used.settled_at {
            created.insert("$lte", settled);
        }
        let during = doc! {"record.requester.owner":used.owner.as_str(),
        "record.created_at":created, "record.scope_mode.type":{"$ne":"replace"}};
        let mut asked = Vec::new();
        for record in self.access_records(&used.agent_id, during).await? {
            let settled = used.settled_at.as_deref().unwrap_or(&record.created_at);
            let times = (used.admitted_at.as_str(), settled);
            if made_by(&record, turn, times).ok_or(GuildShareError::Unavailable)? {
                let one = standing(record, Some(turn));
                asked.push(one.ok_or(GuildShareError::Unavailable)?);
            }
        }
        Ok(asked)
    }

    async fn standing(
        &self,
        share: &GuildShareId,
        requests: &[String],
    ) -> Result<Vec<GuildAccessAsked>, GuildShareError> {
        if requests.is_empty() {
            return Ok(Vec::new());
        }
        let Some(share) = self.guild_shares().get(share).await? else {
            return Ok(Vec::new());
        };
        let only = doc! {"_id":{"$in":requests}};
        let records = self.access_records(&share.current_agent_id, only).await?;
        let asked = records.into_iter().map(|one| standing(one, None));
        asked
            .collect::<Option<_>>()
            .ok_or(GuildShareError::Unavailable)
    }
}

#[cfg(test)]
#[path = "guild_waits_rollout_tests.rs"]
mod rollout_tests;

#[cfg(test)]
#[path = "guild_waits_mongo_tests.rs"]
mod mongo_tests;
