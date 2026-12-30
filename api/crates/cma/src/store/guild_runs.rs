//! Majority-durable record of the work each share has taken from its
//! Guild workspace and not yet given back. One document for each share,
//! under the share's id. A pending question alone includes a screened
//! request. Its receipt replaces the request on confirmation. What a
//! turn gave for the values its work asks for is written beside a fresh
//! claim, and left as it is by every other write.
//!
//! Whoever works on a document claims it first, and every write after that
//! names the claim. Times are the server's, so replicas whose clocks differ
//! agree on when the workspace stops waiting.
//!
//! `expire_at` removes a document whether or not anything works on it, a
//! fixed time after the workspace last confirmed the work.
use cma_trigger::guild_shares::{
    work::{
        work_event_text, GuildQuestion, GuildQuestionState, GuildRun, GuildRunChange, GuildRunEnd,
        GuildRunEnding, GuildRunHold, GuildRunOpening, GuildRunPhase, GuildRunStore, GuildTokens,
        GuildValues, HOLD_SECONDS, RUN_CLAIM_SECONDS, RUN_KEPT_SECONDS,
    },
    GuildShareError, GuildShareId,
};
use mongodb::{
    bson::{deserialize_from_document, doc, DateTime, Document},
    options::ReturnDocument,
    Collection, Database,
};
use serde::Deserialize;
use std::time::Duration;

use super::{durability::majority_collection, MongoSandboxStore};

pub(crate) const COLLECTION: &str = "guild_runs";
const SCHEMA_VERSION: i64 = 1;
const ACTIONS: [&str; 5] = ["find", "insert", "update", "remove", "listIndexes"];
/// How far ahead of this process's clock a document is looked for. Whether
/// it is due is then decided on the server's clock.
const CLOCK_SLACK_MILLIS: i64 = 2_000;
/// How long a document this process cannot read is left alone.
const UNREADABLE_SECONDS: u64 = 600;
/// Documents this process cannot read that one claim passes over.
const UNREADABLE_PASSED: usize = 8;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ending {
    key: String,
    call: String,
    #[serde(default)]
    withheld: Option<bool>,
    #[serde(default)]
    word: Option<String>,
    #[serde(default)]
    counts: Option<bool>,
    #[serde(default)]
    again: Option<bool>,
    #[serde(default)]
    input_tokens: Option<i64>,
    #[serde(default)]
    output_tokens: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    guild_workspace_id: String,
    agent_ref: String,
    work_item_id: String,
    ask_key: String,
    phase: String,
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default)]
    fence: Option<i64>,
    #[serde(default)]
    ending: Option<Ending>,
    #[serde(default)]
    question: Option<GuildQuestion>,
    #[serde(default)]
    values: Option<GuildValues>,
    asked_at: DateTime,
    #[serde(default)]
    taken_at: Option<DateTime>,
    held_from: DateTime,
    #[serde(default)]
    keep_due: Option<DateTime>,
    attempts: i64,
    /// Set when the workspace was stopped while the work was held.
    #[serde(default)]
    halted: Option<bool>,
    claim: i64,
    #[serde(rename = "due_at")]
    _due_at: DateTime,
    lease_until: DateTime,
    #[serde(rename = "expire_at")]
    _expire_at: DateTime,
}

fn millis(seconds: u64) -> i64 {
    i64::try_from(seconds.saturating_mul(1000)).unwrap_or(i64::MAX)
}

fn seconds(at: DateTime) -> Option<u64> {
    u64::try_from(at.timestamp_millis() / 1000).ok()
}

fn at(seconds: u64) -> DateTime {
    DateTime::from_millis(millis(seconds))
}

/// The server's time, `seconds` from now.
fn server_in(seconds: u64) -> Document {
    doc! {"$add":["$$NOW", millis(seconds)]}
}

fn unavailable(_: mongodb::error::Error) -> GuildShareError {
    GuildShareError::Unavailable
}

impl Ending {
    fn decode(self) -> Option<GuildRunEnding> {
        let word = || self.word.clone().filter(|word| work_event_text(word));
        let end = match self.call.as_str() {
            "done" => GuildRunEnd::Done {
                withheld: self.withheld?,
            },
            "given_back" => GuildRunEnd::GivenBack {
                why: word()?,
                counts: self.counts?,
            },
            "failed" => GuildRunEnd::Failed {
                code: word()?,
                again: self.again?,
            },
            "waiting" => GuildRunEnd::Waiting,
            "waiting_for_answer" => GuildRunEnd::WaitingForAnswer { ask_id: word()? },
            "waiting_for_work" => GuildRunEnd::WaitingForWork,
            _ => return None,
        };
        let tokens = match (self.input_tokens, self.output_tokens) {
            (Some(input), Some(output)) => Some(GuildTokens {
                input: u64::try_from(input).ok()?,
                output: u64::try_from(output).ok()?,
            }),
            (None, None) => None,
            _ => return None,
        };
        Some(GuildRunEnding {
            key: self.key,
            end,
            tokens,
        })
    }
}

fn ending(ending: &GuildRunEnding) -> Document {
    let mut stored = doc! {"key":&ending.key};
    match &ending.end {
        GuildRunEnd::Done { withheld } => {
            stored.extend(doc! {"call":"done","withheld":*withheld});
        }
        GuildRunEnd::GivenBack { why, counts } => {
            stored.extend(doc! {"call":"given_back","word":why,"counts":*counts});
        }
        GuildRunEnd::Failed { code, again } => {
            stored.extend(doc! {"call":"failed","word":code,"again":*again});
        }
        GuildRunEnd::Waiting => {
            stored.insert("call", "waiting");
        }
        GuildRunEnd::WaitingForAnswer { ask_id } => {
            stored.extend(doc! {"call":"waiting_for_answer","word":ask_id});
        }
        GuildRunEnd::WaitingForWork => {
            stored.insert("call", "waiting_for_work");
        }
    }
    if let Some(tokens) = ending.tokens {
        let count = |count: u64| i64::try_from(count).unwrap_or(i64::MAX);
        stored.insert("input_tokens", count(tokens.input));
        stored.insert("output_tokens", count(tokens.output));
    }
    stored
}

impl Record {
    fn decode(self) -> Option<GuildRun> {
        if self.document_schema_version != SCHEMA_VERSION {
            return None;
        }
        let phase = GuildRunPhase::parse(&self.phase)?;
        let hold = match (self.run_id, self.fence) {
            (Some(run_id), Some(fence)) => Some(GuildRunHold {
                run_id,
                fence: u64::try_from(fence).ok()?,
            }),
            (None, None) => None,
            _ => return None,
        };
        let ending = match self.ending {
            Some(ending) => Some(ending.decode()?),
            None => None,
        };
        if (phase == GuildRunPhase::Claiming) != hold.is_none()
            || (phase == GuildRunPhase::Finishing) != ending.is_some()
        {
            return None;
        }
        if let Some(question) = &self.question {
            if !matches!(phase, GuildRunPhase::Held | GuildRunPhase::Lost)
                || question.fingerprint.len() != 64
                || !question.fingerprint.bytes().all(|b| b.is_ascii_hexdigit())
                || matches!(&question.state,GuildQuestionState::Posted(id) if !work_event_text(id))
            {
                return None;
            }
        }
        // A turn gives values for work it was given, and only what this
        // service writes there is read.
        let odd = |values: &GuildValues| hold.is_none() || !values.readable();
        if self.values.as_ref().is_some_and(odd) {
            return None;
        }
        // A claim lasts `RUN_CLAIM_SECONDS` from the server's time it was
        // made at.
        let claimed_at = self.lease_until.timestamp_millis() - millis(RUN_CLAIM_SECONDS);
        Some(GuildRun {
            share_id: GuildShareId(self.id),
            guild_workspace_id: self.guild_workspace_id,
            agent_ref: self.agent_ref,
            work_item_id: self.work_item_id,
            ask_key: self.ask_key,
            phase,
            hold,
            question: self.question,
            values: self.values,
            ending,
            now: seconds(DateTime::from_millis(claimed_at.max(0)))?,
            asked_at: seconds(self.asked_at)?,
            taken_at: self.taken_at.and_then(seconds),
            held_from: seconds(self.held_from)?,
            keep_due: self.keep_due.and_then(seconds),
            attempts: u32::try_from(self.attempts).ok()?,
            halted: self.halted == Some(true),
            claim: u64::try_from(self.claim).ok()?,
        })
    }
}

fn held(claimed: &GuildRun) -> Result<Document, GuildShareError> {
    let claim = i64::try_from(claimed.claim).map_err(|_| GuildShareError::Unavailable)?;
    Ok(doc! {"_id":claimed.share_id.as_str(),"claim":claim,"ask_key":&claimed.ask_key})
}

/// Take a fresh claim in the same write that rules out submission.
/// The previous binary passes over unknown fields. On rollback, expiry
/// frees the share shortly after Guild's lease expires.
fn reservation(
    run: &GuildRun,
    question: &GuildQuestion,
) -> Result<(Document, Document), GuildShareError> {
    let hold = run.hold.as_ref().ok_or(GuildShareError::Unavailable)?;
    let fence = i64::try_from(hold.fence).map_err(|_| GuildShareError::Unavailable)?;
    let filter = doc! {"_id":run.share_id.as_str(),"ask_key":&run.ask_key,
    "run_id":&hold.run_id,"fence":fence,"phase":"held","halted":{"$ne":true},
    "question":{"$exists":false},
    "$expr":{"$gt":[{"$add":["$held_from",millis(HOLD_SECONDS)]},"$$NOW"]}};
    let question =
        mongodb::bson::serialize_to_document(question).map_err(|_| GuildShareError::Unavailable)?;
    let update = doc! {"$set":{"question":{"$literal":question},"claim":{"$add":["$claim",1_i64]},
    "lease_until":server_in(RUN_CLAIM_SECONDS),"expire_at":server_in(2*HOLD_SECONDS)}};
    Ok((filter, update))
}

pub(crate) struct MongoGuildRunStore {
    rows: Collection<Document>,
}

impl MongoGuildRunStore {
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
        metrics::counter!("cma_guild_runs_unreadable_total").increment(1);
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
impl GuildRunStore for MongoGuildRunStore {
    async fn open(&self, work: &GuildRunOpening) -> Result<bool, GuildShareError> {
        // Due since the beginning of time: at once, on any clock.
        let at_once = DateTime::from_millis(0);
        // This process's clock is near enough for times so far off, and
        // the first claim sets the ones that are counted from.
        let now = DateTime::now();
        let kept = DateTime::from_millis(now.timestamp_millis() + millis(RUN_KEPT_SECONDS));
        let opened = self
            .rows
            .update_one(
                doc! {"_id":work.share_id.as_str()},
                doc! {"$setOnInsert":{"document_schema_version":SCHEMA_VERSION,
                "guild_workspace_id":&work.guild_workspace_id,
                "agent_ref":&work.agent_ref,"work_item_id":&work.work_item_id,
                "ask_key":&work.ask_key,"phase":GuildRunPhase::Claiming.as_str(),
                "asked_at":now,"held_from":now,"attempts":0_i64,"claim":0_i64,
                "due_at":at_once,"lease_until":at_once,"expire_at":kept}},
            )
            .upsert(true)
            .await
            .map_err(unavailable)?;
        Ok(opened.upserted_id.is_some())
    }

    async fn get(&self, share: &GuildShareId) -> Result<Option<GuildRun>, GuildShareError> {
        let row = self.rows.find_one(doc! {"_id":share.as_str()});
        let Some(row) = row.await.map_err(unavailable)? else {
            return Ok(None);
        };
        let record = deserialize_from_document::<Record>(row).ok();
        let record = record.and_then(Record::decode);
        record.map(Some).ok_or(GuildShareError::Unavailable)
    }

    async fn reserve_question(
        &self,
        run: &GuildRun,
        question: &GuildQuestion,
    ) -> Result<Option<GuildRun>, GuildShareError> {
        let (filter, update) = reservation(run, question)?;
        let row = self
            .rows
            .find_one_and_update(filter, vec![update])
            .return_document(ReturnDocument::After)
            .await
            .map_err(unavailable)?;
        row.map(|doc| {
            deserialize_from_document::<Record>(doc)
                .ok()
                .and_then(Record::decode)
                .ok_or(GuildShareError::Unavailable)
        })
        .transpose()
    }

    async fn record_values(
        &self,
        run: &GuildRun,
        values: &GuildValues,
    ) -> Result<Option<GuildRun>, GuildShareError> {
        self.values_recorded(run, values).await
    }

    async fn claim(&self) -> Result<Option<GuildRun>, GuildShareError> {
        for _ in 0..UNREADABLE_PASSED {
            // The index bounds the search by this process's clock, and the
            // server's clock decides.
            let soon =
                DateTime::from_millis(DateTime::now().timestamp_millis() + CLOCK_SLACK_MILLIS);
            let due = doc! {"due_at":{"$lte":soon},"$expr":{"$and":[
            {"$lte":["$due_at","$$NOW"]},{"$lte":["$lease_until","$$NOW"]}]}};
            // The first claim is when the work is first asked for: what
            // the workspace waits from is counted from then.
            let first = |field: &str| doc! {"$cond":[{"$eq":["$claim",0_i64]},"$$NOW",field]};
            let claimed = self
                .rows
                .find_one_and_update(
                    due,
                    vec![doc! {"$set":{"lease_until":server_in(RUN_CLAIM_SECONDS),
                    "asked_at":first("$asked_at"),"held_from":first("$held_from"),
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
            match record.and_then(Record::decode) {
                Some(claimed) => return Ok(Some(claimed)),
                None => self.pass_over(&row).await?,
            }
        }
        Ok(None)
    }

    async fn change(
        &self,
        claimed: &GuildRun,
        change: &GuildRunChange,
    ) -> Result<bool, GuildShareError> {
        let next = claimed.with(change);
        let mut set = doc! {"phase":next.phase.as_str(),"attempts":0_i64,
        "held_from":at(next.held_from)};
        let mut unset = Document::new();
        match next.keep_due {
            Some(due) => {
                set.insert("keep_due", at(due));
            }
            None => {
                unset.insert("keep_due", "");
            }
        }
        if let Some(taken) = next.taken_at {
            set.insert("taken_at", at(taken));
        }
        if let Some(hold) = &next.hold {
            let fence = i64::try_from(hold.fence).map_err(|_| GuildShareError::Unavailable)?;
            set.extend(doc! {"run_id":&hold.run_id,"fence":fence});
        }
        if let Some(decided) = &next.ending {
            set.insert("ending", ending(decided));
        }
        if let GuildRunChange::Question(question) = change {
            set.insert(
                "question",
                mongodb::bson::serialize_to_document(question)
                    .map_err(|_| GuildShareError::Unavailable)?,
            );
        } else if claimed.question.is_some() && next.question.is_none() {
            unset.insert("question", "");
        }
        if next.question.is_some()
            || matches!(
                next.ending.as_ref().map(|e| &e.end),
                Some(GuildRunEnd::WaitingForAnswer { .. })
            )
        {
            set.insert("expire_at", at(claimed.now + 2 * HOLD_SECONDS));
        } else if claimed.keeps(change) {
            // The workspace confirmed work that is still to be done, and
            // the document is kept from the claim under which it did.
            set.insert("expire_at", at(claimed.now + RUN_KEPT_SECONDS));
        }
        let mut update = doc! {"$set":set};
        if !unset.is_empty() {
            update.insert("$unset", unset);
        }
        let written = self.rows.update_one(held(claimed)?, update).await;
        Ok(written.map_err(unavailable)?.matched_count == 1)
    }

    async fn rest(
        &self,
        claimed: &GuildRun,
        again_in: Duration,
        unanswered: bool,
    ) -> Result<bool, GuildShareError> {
        let mut set = doc! {"lease_until":"$$NOW","due_at":server_in(again_in.as_secs())};
        if unanswered {
            let attempts = doc! {"$min":[{"$add":["$attempts",1_i64]}, i64::from(u32::MAX)]};
            set.insert("attempts", attempts);
        }
        let written = self
            .rows
            .update_one(held(claimed)?, vec![doc! {"$set":set}])
            .await;
        Ok(written.map_err(unavailable)?.matched_count == 1)
    }

    async fn close(&self, claimed: &GuildRun) -> Result<bool, GuildShareError> {
        let removed = self.rows.delete_one(held(claimed)?).await;
        Ok(removed.map_err(unavailable)?.deleted_count == 1)
    }

    async fn hasten(&self, run_id: &str) -> Result<(), GuildShareError> {
        // Work that is held always has a time at which the workspace is
        // told so next.
        let holding = doc! {"run_id":run_id,"phase":GuildRunPhase::Held.as_str(),
        "keep_due":{"$exists":true}};
        let now = vec![doc! {"$set":{"due_at":{"$min":["$due_at","$$NOW"]},
        "keep_due":{"$min":["$keep_due","$$NOW"]}}}];
        self.rows
            .update_one(holding, now)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn halt(&self, guild_workspace_id: &str) -> Result<(), GuildShareError> {
        let held = doc! {"guild_workspace_id":guild_workspace_id,
        "phase":GuildRunPhase::Held.as_str()};
        let halted = vec![doc! {"$set":{"halted":true,
        "due_at":{"$min":["$due_at","$$NOW"]}}}];
        self.rows
            .update_many(held, halted)
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}

fn authorized(status: &Document, database: &str) -> Result<(), &'static str> {
    let required = doc! {"privileges":[
    {"resource":{"db":database,"collection":COLLECTION},"actions":ACTIONS.to_vec()}]};
    cma_service_auth::mongodb_authority::verify_shared_schema(status, database, &required)
        .map_err(|_| "guild run authority is incomplete")
}

/// The schema step has completed and this credential can use what it
/// created.
pub(super) async fn ready(database: &Database) -> Result<(), &'static str> {
    if !super::migrations::guild_runs::inspect(database)
        .await?
        .is_empty()
    {
        return Err("guild run schema must be migrated");
    }
    let status = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| "guild run authority unavailable")?;
    authorized(&status, database.name())
}

impl MongoSandboxStore {
    /// With the switch on, refuse to serve before work taken from a
    /// workspace can be recorded: work taken with nothing on record would
    /// never be given back.
    pub(crate) async fn require_guild_runs(&self, enabled: bool) -> Result<(), &'static str> {
        if enabled {
            ready(&self.guild_share_database()).await?;
        }
        Ok(())
    }

    pub(crate) fn guild_runs(&self) -> MongoGuildRunStore {
        MongoGuildRunStore::handles(&self.guild_share_database())
    }
}

#[path = "guild_run_values.rs"]
mod values;

#[cfg(test)]
#[path = "guild_runs_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "guild_question_tests.rs"]
mod question_tests;
#[cfg(test)]
#[path = "guild_run_values_tests.rs"]
mod values_tests;
