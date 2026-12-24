//! Majority-durable marks against the uses of launch grants. A use has one
//! document, under its own id, and every change to it is one conditional
//! write stamped with the server's clock, so MongoDB orders a stop against
//! the answer to an approval and two replicas leave what one would have.
use layer2_core::{
    guild_shares::{
        launch::{
            GuildLaunchGrant, GuildLaunchMark, GuildLaunchMarkStore, GuildLaunchStop,
            GuildLaunchStopReason, GuildLaunchUse, GuildLaunchUseId, GuildLaunchUseState,
            MAX_GRANT_SECONDS,
        },
        GuildShareError,
    },
    sandbox::agent_io::CommandLedgerError,
    SubjectId,
};
use mongodb::{
    bson::{doc, DateTime, Document},
    options::ReturnDocument,
    ClientSession, Collection, Database,
};
use serde::{Deserialize, Serialize};

use super::{server_now, stored, unavailable, MARKS, USES};
use crate::store::{agent_commands::ApplyError, durability::majority_collection};

const SCHEMA_VERSION: i64 = 1;
/// A concurrent first write for the same use is tried once more.
const ATTEMPTS: usize = 2;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkRecord {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    owner: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    waiting_since: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stop: Option<GuildLaunchStop>,
    /// A mark is removed thirty days after it was first written. No grant
    /// lasts longer, and from its end on the grant's own record stops what
    /// it started.
    expire_at: DateTime,
}

impl MarkRecord {
    fn decode(self) -> Result<GuildLaunchMark, GuildShareError> {
        let stamped = |stamp: &Option<String>| {
            stamp
                .as_deref()
                .is_none_or(|stamp| layer2_core::seconds_from_rfc3339(stamp).is_some())
        };
        let stopped = self.stop.as_ref().map(|stop| stop.at.clone());
        if self.document_schema_version != SCHEMA_VERSION
            || !stamped(&self.waiting_since)
            || !stamped(&stopped)
        {
            return Err(GuildShareError::Unavailable);
        }
        Ok(GuildLaunchMark {
            use_id: GuildLaunchUseId(self.id),
            owner: SubjectId::new(self.owner),
            waiting_since: self.waiting_since,
            stop: self.stop,
        })
    }
}

fn decode(row: Document) -> Result<GuildLaunchMark, GuildShareError> {
    mongodb::bson::deserialize_from_document::<MarkRecord>(row)
        .map_err(|_| GuildShareError::Unavailable)?
        .decode()
}

/// The reasons that stop a turn which has begun, as they are stored.
fn interrupting() -> Vec<&'static str> {
    GuildLaunchStopReason::ALL
        .into_iter()
        .filter(|reason| reason.interrupts())
        .map(GuildLaunchStopReason::as_str)
        .collect()
}

/// Whether a stop for `reason` may be recorded over what the document
/// holds: the first stop stands, except that one which leaves a begun turn
/// alone gives way to one that interrupts it.
fn takes(reason: GuildLaunchStopReason) -> Document {
    if reason.interrupts() {
        doc! {"$not":[{"$in":["$stop.reason",interrupting()]}]}
    } else {
        doc! {"$eq":[{"$type":"$stop"},"missing"]}
    }
}

/// What every first write gives the document, and no later write changes.
fn founded(of: &GuildLaunchUse) -> Result<Document, GuildShareError> {
    let kept = stored(MAX_GRANT_SECONDS)?;
    Ok(doc! {
        "document_schema_version":{"$ifNull":["$document_schema_version",SCHEMA_VERSION]},
        "owner":{"$ifNull":["$owner",{"$literal":of.owner.as_str()}]},
        "expire_at":{"$ifNull":["$expire_at",
            {"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":kept}}]},
    })
}

pub(crate) struct MongoGuildLaunchMarkStore {
    rows: Collection<Document>,
}

impl MongoGuildLaunchMarkStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            rows: majority_collection(database, MARKS),
        }
    }

    /// Writes `set` to the mark of `of`, creating the mark first if the use
    /// has none, and returns it as it stands afterwards.
    async fn amend(
        &self,
        of: &GuildLaunchUse,
        set: Document,
    ) -> Result<GuildLaunchMark, GuildShareError> {
        let mut fields = founded(of)?;
        fields.extend(set);
        for _ in 0..ATTEMPTS {
            let written = self
                .rows
                .find_one_and_update(
                    doc! {"_id":of.use_id.as_str()},
                    vec![doc! {"$set":fields.clone()}],
                )
                .upsert(true)
                .return_document(ReturnDocument::After)
                .await;
            match written {
                Ok(row) => return decode(row.ok_or(GuildShareError::Unavailable)?),
                // Another writer created the mark first: write to theirs.
                Err(error) if crate::store::sandbox_mongo::is_duplicate_key(&error) => {}
                Err(error) => return Err(unavailable(error)),
            }
        }
        Err(GuildShareError::Unavailable)
    }
}

#[async_trait::async_trait]
impl GuildLaunchMarkStore for MongoGuildLaunchMarkStore {
    async fn get(&self, id: &GuildLaunchUseId) -> Result<Option<GuildLaunchMark>, GuildShareError> {
        self.rows
            .find_one(doc! {"_id":id.as_str()})
            .await
            .map_err(unavailable)?
            .map(decode)
            .transpose()
    }

    async fn stop(
        &self,
        of: &GuildLaunchUse,
        reason: GuildLaunchStopReason,
    ) -> Result<GuildLaunchMark, GuildShareError> {
        let stop = doc! {"reason":reason.as_str(),"at":server_now()};
        self.amend(of, doc! {"stop":{"$cond":[takes(reason),stop,"$stop"]}})
            .await
    }

    async fn wait(&self, of: &GuildLaunchUse) -> Result<(), GuildShareError> {
        let since = doc! {"$ifNull":["$waiting_since",server_now()]};
        self.amend(of, doc! {"waiting_since":since}).await.map(drop)
    }

    async fn resume(&self, id: &GuildLaunchUseId, since: &str) -> Result<(), GuildShareError> {
        self.rows
            .update_one(
                doc! {"_id":id.as_str(),"waiting_since":since},
                doc! {"$unset":{"waiting_since":""}},
            )
            .await
            .map(drop)
            .map_err(unavailable)
    }

    async fn overdue(&self, id: &GuildLaunchUseId, since: &str) -> Result<bool, GuildShareError> {
        let reason = GuildLaunchStopReason::ApprovalOverdue.as_str();
        // The answer to the approval removes `waiting_since` in its own
        // transaction, so only one of the two finds the document as it read it.
        let stopped = self
            .rows
            .update_one(
                doc! {"_id":id.as_str(),"waiting_since":since,
                "stop.reason":{"$nin":interrupting()}},
                vec![doc! {"$set":{"stop":{"reason":reason,"at":server_now()}}}],
            )
            .await
            .map_err(unavailable)?;
        Ok(stopped.matched_count == 1)
    }

    async fn lift(
        &self,
        id: &GuildLaunchUseId,
        stop: &GuildLaunchStop,
    ) -> Result<(), GuildShareError> {
        self.rows
            .update_one(
                doc! {"_id":id.as_str(),"stop.reason":stop.reason.as_str(),"stop.at":&stop.at},
                doc! {"$unset":{"stop":""}},
            )
            .await
            .map(drop)
            .map_err(unavailable)
    }
}

async fn read_in(
    database: &Database,
    use_id: &str,
    session: &mut ClientSession,
) -> Result<Option<GuildLaunchMark>, ApplyError> {
    majority_collection::<Document>(database, MARKS)
        .find_one(doc! {"_id":use_id})
        .session(session)
        .await?
        .map(decode)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt.into())
}

/// Whether a stop is recorded against the use `use_id`, as the transaction
/// that would begin its turn sees it. Any stop holds back a command that
/// has not begun.
pub(super) async fn stopped_in(
    database: &Database,
    use_id: &str,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let mark = read_in(database, use_id, session).await?;
    Ok(mark.is_some_and(|mark| mark.stop.is_some()))
}

/// Whether the turn `turn`, begun under `grant`, may take the answer to an
/// approval, as the transaction that would record the answer sees it. None
/// is taken once a stop interrupts the turn. Otherwise the wait recorded
/// for the approval ends here, in the same transaction, so the next
/// approval the turn asks for is timed from its own beginning.
pub(super) async fn answer_in(
    database: &Database,
    grant: &GuildLaunchGrant,
    turn: u64,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let turn = stored(turn).map_err(|_| CommandLedgerError::Corrupt)?;
    let open = majority_collection::<Document>(database, USES)
        .find_one(doc! {"share_id":grant.share_id.as_str(),"open":true,
        "grant_id":grant.grant_id.as_str(),
        "state":GuildLaunchUseState::Started.as_str(),"turn_sequence":turn})
        .projection(doc! {"_id":1})
        .session(&mut *session)
        .await?;
    // No such use holds the share: nothing is recorded against the turn.
    let Some(open) = open else {
        return Ok(true);
    };
    let use_id = open
        .get_str("_id")
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let Some(mark) = read_in(database, use_id, session).await? else {
        return Ok(true);
    };
    if mark.interrupting().is_some() {
        return Ok(false);
    }
    if mark.waiting_since.is_some() {
        majority_collection::<Document>(database, MARKS)
            .update_one(doc! {"_id":use_id}, doc! {"$unset":{"waiting_since":""}})
            .session(session)
            .await?;
    }
    Ok(true)
}
