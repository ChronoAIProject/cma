//! Majority-durable record of what each Guild workspace has been told of
//! the shares made with it. One document for each share, under the share's
//! id, holding ids and states and nothing of any person.
//!
//! Whoever works on a document claims it first, and every write after that
//! names the claim. Times are the server's, so replicas whose clocks differ
//! agree on when a claim has run out.
//!
//! `expire_at` removes a document whether or not anything works on it. It
//! is set while the workspace has been told nothing, while the share is
//! being taken back, and from the erasure of the share with its owner's
//! account.
//!
//! What is noted on a document from outside the rounds that tell the
//! workspace is written in `roster`.
use cma_trigger::guild_shares::{
    work::{
        GuildAvailability, GuildListingRefusal, GuildRegistration, GuildRegistrationStep,
        GuildRegistrationStore, GuildTold, CLAIM_SECONDS, REFRESH_SECONDS, WITHDRAWAL_KEPT_SECONDS,
    },
    GuildShareError, GuildShareId,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{deserialize_from_document, doc, Bson, DateTime, Document},
    options::ReturnDocument,
    ClientSession, Collection, Database,
};
use serde::Deserialize;
use std::time::Duration;

use super::{durability::majority_collection, MongoSandboxStore};

#[path = "guild_registration_roster.rs"]
mod roster;

pub(crate) const COLLECTION: &str = "guild_registrations";
const SCHEMA_VERSION: i64 = 1;
const ACTIONS: [&str; 5] = ["find", "insert", "update", "remove", "listIndexes"];
const LISTED: &str = "listed";
const WITHDRAWN: &str = "withdrawn";
/// Set when the share was erased with its owner's account. Nothing of the
/// share is listed after that.
const SHARE_ERASED: &str = "share_erased";
/// How far ahead of this process's clock a document is looked for. Whether
/// it is due is then decided on the server's clock.
const CLOCK_SLACK_MILLIS: i64 = 2_000;
/// How long a document this process cannot read is left alone.
const UNREADABLE_SECONDS: u64 = 600;
/// Documents this process cannot read that one claim passes over.
const UNREADABLE_PASSED: usize = 8;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    guild_workspace_id: String,
    #[serde(default)]
    agent_ref: Option<String>,
    #[serde(default)]
    told: Option<String>,
    /// How a listed share was said to take work.
    #[serde(default)]
    availability: Option<String>,
    /// Whether the listing was told as one of an Agent that hands in the
    /// values a workspace asks for. This version writes none: it tells
    /// no listing so, and removes this from one it tells.
    #[serde(default)]
    values: Option<bool>,
    confirmed: bool,
    #[serde(default)]
    confirmed_at: Option<DateTime>,
    attempts: i64,
    #[serde(default)]
    refusal: Option<String>,
    claim: i64,
    #[serde(rename = "due_at")]
    _due_at: DateTime,
    lease_until: DateTime,
    #[serde(default, rename = "expire_at")]
    _expire_at: Option<DateTime>,
    #[serde(default, rename = "share_erased")]
    _share_erased: Option<bool>,
    /// Until when the share takes no work, after work it could not
    /// start. `cool_step` and `cooled_for` say how often in a row that
    /// was, and for which work last.
    #[serde(default)]
    cool_until: Option<DateTime>,
    #[serde(default, rename = "cool_step")]
    _cool_step: Option<i64>,
    #[serde(default, rename = "cooled_for")]
    _cooled_for: Option<String>,
    /// When the workspace's open work is next looked for.
    #[serde(default, rename = "sweep_due")]
    _sweep_due: Option<DateTime>,
    /// How often the workspace said that the listed Agent changed, and
    /// how many of those times were looked into.
    #[serde(default)]
    hints: Option<i64>,
    #[serde(default)]
    heeded: Option<i64>,
    #[serde(default)]
    reconnected: Option<bool>,
}

impl Record {
    /// `claimed` says the document was just claimed, which is when it is
    /// known whether its confirmation is stale.
    fn decode(self, claimed: bool) -> Option<GuildRegistration> {
        if self.document_schema_version != SCHEMA_VERSION {
            return None;
        }
        let told = match (self.told.as_deref(), self.availability.as_deref()) {
            (None, None) => None,
            (Some(LISTED), Some(availability)) => Some(GuildTold::Listed {
                availability: GuildAvailability::parse(availability)?,
            }),
            (Some(WITHDRAWN), None) => Some(GuildTold::Withdrawn),
            _ => return None,
        };
        let refusal = match self.refusal.as_deref() {
            Some(refusal) => Some(GuildListingRefusal::parse(refusal)?),
            None => None,
        };
        // A claim lasts `CLAIM_SECONDS` from the server's time it was
        // made at.
        let claimed_at = self.lease_until.timestamp_millis() - millis(CLAIM_SECONDS);
        let stale = claimed
            && self
                .confirmed_at
                .is_some_and(|at| at.timestamp_millis() + millis(REFRESH_SECONDS) <= claimed_at);
        // A record that is only read is read against this process's
        // clock, which is near enough for a wait of minutes.
        let now = match claimed {
            true => claimed_at,
            false => DateTime::now().timestamp_millis(),
        };
        let cooling = self.cool_until.map(|until| until.timestamp_millis() - now);
        let cooling = cooling.and_then(|left| u64::try_from(left).ok());
        let count = |count: Option<i64>| u64::try_from(count.unwrap_or(0)).ok();
        Some(GuildRegistration {
            share_id: GuildShareId(self.id),
            guild_workspace_id: self.guild_workspace_id,
            agent_ref: self.agent_ref,
            told,
            told_values: self.values == Some(true),
            confirmed: self.confirmed,
            stale,
            attempts: u32::try_from(self.attempts).ok()?,
            refusal,
            cooling: cooling.filter(|left| *left > 0).map(Duration::from_millis),
            hints: count(self.hints)?,
            heeded: count(self.heeded)?,
            reconnected: self.reconnected == Some(true),
            claim: u64::try_from(self.claim).ok()?,
        })
    }
}

fn millis(seconds: u64) -> i64 {
    i64::try_from(seconds.saturating_mul(1000)).unwrap_or(i64::MAX)
}

/// The server's time, `seconds` from now.
fn server_in(seconds: u64) -> Document {
    doc! {"$add":["$$NOW", millis(seconds)]}
}

fn unavailable(_: mongodb::error::Error) -> GuildShareError {
    GuildShareError::Unavailable
}

/// Words that reach a pipeline as they are, whatever they look like.
fn literal(value: &str) -> Document {
    doc! {"$literal":value}
}

fn held(claimed: &GuildRegistration) -> Result<Document, GuildShareError> {
    let claim = i64::try_from(claimed.claim).map_err(|_| GuildShareError::Unavailable)?;
    Ok(doc! {"_id":claimed.share_id.as_str(),"claim":claim})
}

/// What erasing `shares` with their owner's account does to what the
/// workspaces were told of them, within the transaction that erases them.
/// Nothing of them is listed again, each is kept no longer than a
/// withdrawal that cannot be made, and each is due at once unless it is
/// waiting out a failure. A time already running is not moved.
pub(in crate::store) async fn shares_erased(
    database: &Database,
    session: &mut ClientSession,
    shares: &[Bson],
) -> mongodb::error::Result<()> {
    let kept = doc! {"$ifNull":["$expire_at",server_in(WITHDRAWAL_KEPT_SECONDS)]};
    let due = doc! {"$cond":[{"$eq":["$attempts",0_i64]},
    {"$min":["$due_at","$$NOW"]},"$due_at"]};
    majority_collection::<Document>(database, COLLECTION)
        .update_many(
            doc! {"_id":{"$in":shares}},
            vec![doc! {"$set":{SHARE_ERASED:true,"expire_at":kept,"due_at":due}}],
        )
        .session(session)
        .await?;
    Ok(())
}

pub(crate) struct MongoGuildRegistrationStore {
    rows: Collection<Document>,
}

impl MongoGuildRegistrationStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            rows: majority_collection(database, COLLECTION),
        }
    }

    /// Puts a document this process cannot read out of the way for a
    /// while, so that the ones after it are reached.
    async fn pass_over(&self, row: &Document) -> Result<(), GuildShareError> {
        let (Ok(id), Ok(claim)) = (row.get_str("_id"), row.get_i64("claim")) else {
            return Err(GuildShareError::Unavailable);
        };
        metrics::counter!("cma_guild_registrations_unreadable_total").increment(1);
        self.rows
            .update_one(
                doc! {"_id":id,"claim":claim},
                vec![doc! {"$set":{"due_at":server_in(UNREADABLE_SECONDS),"lease_until":"$$NOW"}}],
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl GuildRegistrationStore for MongoGuildRegistrationStore {
    async fn enrolled(
        &self,
        shares: &[GuildShareId],
    ) -> Result<Vec<GuildShareId>, GuildShareError> {
        let ids: Vec<&str> = shares.iter().map(GuildShareId::as_str).collect();
        let mut found = self
            .rows
            .find(doc! {"_id":{"$in":ids}})
            .projection(doc! {"_id":1})
            .await
            .map_err(unavailable)?;
        let mut known = Vec::new();
        while let Some(row) = found.try_next().await.map_err(unavailable)? {
            let id = row
                .get_str("_id")
                .map_err(|_| GuildShareError::Unavailable)?;
            known.push(GuildShareId(id.to_owned()));
        }
        Ok(known)
    }

    async fn enroll(
        &self,
        share: &GuildShareId,
        guild_workspace_id: &str,
    ) -> Result<(), GuildShareError> {
        // Due since the beginning of time: at once, on any clock.
        let at_once = DateTime::from_millis(0);
        // This process's clock is near enough for a time so far off.
        let kept = DateTime::now().timestamp_millis() + millis(WITHDRAWAL_KEPT_SECONDS);
        self.rows
            .update_one(
                doc! {"_id":share.as_str()},
                doc! {"$setOnInsert":{"document_schema_version":SCHEMA_VERSION,
                "guild_workspace_id":guild_workspace_id,"confirmed":false,
                "attempts":0_i64,"claim":0_i64,"due_at":at_once,"lease_until":at_once,
                "expire_at":DateTime::from_millis(kept)}},
            )
            .upsert(true)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn get(
        &self,
        share: &GuildShareId,
    ) -> Result<Option<GuildRegistration>, GuildShareError> {
        let row = self.rows.find_one(doc! {"_id":share.as_str()});
        let Some(row) = row.await.map_err(unavailable)? else {
            return Ok(None);
        };
        let record = deserialize_from_document::<Record>(row).ok();
        let record = record.and_then(|record| record.decode(false));
        record.map(Some).ok_or(GuildShareError::Unavailable)
    }

    async fn claim(&self) -> Result<Option<GuildRegistration>, GuildShareError> {
        for _ in 0..UNREADABLE_PASSED {
            // The index bounds the search by this process's clock, and the
            // server's clock decides.
            let soon =
                DateTime::from_millis(DateTime::now().timestamp_millis() + CLOCK_SLACK_MILLIS);
            let due = doc! {"due_at":{"$lte":soon},"$expr":{"$and":[
            {"$lte":["$due_at","$$NOW"]},{"$lte":["$lease_until","$$NOW"]}]}};
            let claimed = self
                .rows
                .find_one_and_update(
                    due,
                    vec![doc! {"$set":{"lease_until":server_in(CLAIM_SECONDS),
                    "claim":{"$add":["$claim",1_i64]}}}],
                )
                .sort(doc! {"due_at":1})
                .return_document(ReturnDocument::After)
                .await
                .map_err(unavailable)?;
            let Some(row) = claimed else {
                return Ok(None);
            };
            let record = deserialize_from_document::<Record>(row.clone()).ok();
            match record.and_then(|record| record.decode(true)) {
                Some(claimed) => return Ok(Some(claimed)),
                None => self.pass_over(&row).await?,
            }
        }
        Ok(None)
    }

    async fn intend(
        &self,
        claimed: &GuildRegistration,
        told: &GuildTold,
    ) -> Result<bool, GuildShareError> {
        let mut held = held(claimed)?;
        let change = match told {
            GuildTold::Listed { availability } => {
                held.insert(SHARE_ERASED, doc! {"$ne":true});
                vec![
                    doc! {"$set":{"told":literal(LISTED),
                    "availability":literal(availability.as_str()),"confirmed":false}},
                    doc! {"$unset":["expire_at","values"]},
                ]
            }
            // The time it is kept at most runs from the first time it set
            // out to be taken back.
            GuildTold::Withdrawn => vec![
                doc! {"$set":{"told":literal(WITHDRAWN),"confirmed":false,"expire_at":
                {"$ifNull":["$expire_at",server_in(WITHDRAWAL_KEPT_SECONDS)]}}},
                doc! {"$unset":["availability","agent_ref","values"]},
            ],
        };
        let written = self.rows.update_one(held, change).await;
        Ok(written.map_err(unavailable)?.matched_count == 1)
    }

    async fn settle(
        &self,
        claimed: &GuildRegistration,
        step: &GuildRegistrationStep,
    ) -> Result<bool, GuildShareError> {
        let mut set = doc! {"lease_until":"$$NOW"};
        let mut unset: Vec<&str> = Vec::new();
        // What the record was read as asked is settled by a step that
        // confirms how the listing stands. What was asked since is not,
        // and makes the record due at once.
        let hints = i64::try_from(claimed.hints).map_err(|_| GuildShareError::Unavailable)?;
        let mut settles = |set: &mut Document, due: Document, look_again: Option<Duration>| {
            let due = match look_again {
                Some(again) => doc! {"$min":[due, server_in(again.as_secs())]},
                None => due,
            };
            let asked_since = doc! {"$gt":[{"$ifNull":["$hints",0_i64]}, hints]};
            set.extend(doc! {"due_at":{"$cond":[asked_since,"$$NOW",due]},
            "heeded":hints,"attempts":0_i64});
            unset.extend(["refusal", "reconnected"]);
        };
        match step {
            GuildRegistrationStep::Confirmed {
                agent_ref,
                look_again,
            } => {
                set.extend(doc! {"agent_ref":literal(agent_ref),"confirmed":true,
                "confirmed_at":"$$NOW"});
                settles(&mut set, server_in(REFRESH_SECONDS), *look_again);
            }
            GuildRegistrationStep::Unchanged { look_again } => {
                let confirmed = doc! {"$ifNull":["$confirmed_at","$$NOW"]};
                let stale = doc! {"$add":[confirmed, millis(REFRESH_SECONDS)]};
                settles(&mut set, stale, *look_again);
            }
            GuildRegistrationStep::Waiting(again_in) => {
                set.insert("due_at", server_in(again_in.as_secs()));
            }
            GuildRegistrationStep::Failed { refusal, again_in } => {
                let attempts = doc! {"$min":[{"$add":["$attempts",1_i64]}, i64::from(u32::MAX)]};
                set.extend(doc! {"attempts":attempts,"due_at":server_in(again_in.as_secs())});
                match refusal {
                    Some(refusal) => {
                        set.insert("refusal", literal(refusal.as_str()));
                    }
                    None => unset.push("refusal"),
                }
            }
        }
        let mut change = vec![doc! {"$set":set}];
        if !unset.is_empty() {
            let unset: Vec<Bson> = unset.into_iter().map(Bson::from).collect();
            change.push(doc! {"$unset":unset});
        }
        let written = self.rows.update_one(held(claimed)?, change).await;
        Ok(written.map_err(unavailable)?.matched_count == 1)
    }

    async fn remove(&self, claimed: &GuildRegistration) -> Result<bool, GuildShareError> {
        let removed = self.rows.delete_one(held(claimed)?).await;
        Ok(removed.map_err(unavailable)?.deleted_count == 1)
    }

    async fn hasten(&self, share: &GuildShareId) -> Result<(), GuildShareError> {
        self.rows
            .update_one(
                doc! {"_id":share.as_str(),"attempts":0_i64},
                vec![doc! {"$set":{"due_at":{"$min":["$due_at","$$NOW"]}}}],
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}

fn authorized(status: &Document, database: &str) -> Result<(), &'static str> {
    let required = doc! {"privileges":[
    {"resource":{"db":database,"collection":COLLECTION},"actions":ACTIONS.to_vec()}]};
    cma_service_auth::mongodb_authority::verify_shared_schema(status, database, &required)
        .map_err(|_| "guild registration authority is incomplete")
}

/// The schema step has completed and this credential can use what it
/// created.
pub(super) async fn ready(database: &Database) -> Result<(), &'static str> {
    if !super::migrations::guild_registrations::inspect(database)
        .await?
        .is_empty()
    {
        return Err("guild registration schema must be migrated");
    }
    let status = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| "guild registration authority unavailable")?;
    authorized(&status, database.name())
}

impl MongoSandboxStore {
    /// With the switch on, refuse to serve before what the workspaces are
    /// told can be recorded: a share listed with nothing on record would
    /// never be taken back.
    pub(crate) async fn require_guild_registrations(
        &self,
        enabled: bool,
    ) -> Result<(), &'static str> {
        if enabled {
            ready(&self.guild_share_database()).await?;
        }
        Ok(())
    }

    pub(crate) fn guild_registrations(&self) -> MongoGuildRegistrationStore {
        MongoGuildRegistrationStore::handles(&self.guild_share_database())
    }
}

#[cfg(test)]
#[path = "guild_registrations_mongo_tests.rs"]
mod mongo_tests;
