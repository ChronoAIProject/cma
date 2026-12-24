//! Majority-durable notices that a person can no longer sign in. A notice
//! is one document under its own id, so the same notice delivered twice is
//! one document, and it is stamped with the server's clock. It names its
//! person only until it has been acted on; after that the document is the
//! record that this notice was taken, kept until its deadline.
use layer2_core::{
    account_deletion::subject_hash,
    account_presence::{
        AccountDisableNotice, AccountNoticeStore, AccountNoticesUnavailable, DueAccountNotice,
    },
    SubjectId,
};
use mongodb::{
    bson::{doc, Bson, DateTime, Document},
    Collection, Database,
};
use serde::Deserialize;

use super::{durability::majority_collection, guild_launch::server_now, MongoSandboxStore};
use futures_util::TryStreamExt;

pub(crate) const COLLECTION: &str = "account_disable_notices";
const SCHEMA_VERSION: i64 = 1;
/// A notice is removed a week after it arrived. Its source sends one again
/// for a day at most, and a delivery signed longer ago than a few minutes
/// is refused before it gets here.
const KEPT_SECONDS: i64 = 7 * 24 * 60 * 60;
/// A concurrent first write of the same notice is tried once more.
const ATTEMPTS: usize = 2;
const PENDING: &str = "pending";
const FINISHED: &str = "finished";
const ACTIONS: [&str; 5] = ["find", "insert", "update", "remove", "listIndexes"];

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    #[serde(rename = "_id")]
    id: String,
    document_schema_version: i64,
    /// Present until the notice is finished.
    #[serde(default)]
    subject: Option<String>,
    /// Kept after `subject` is gone: which person a finished notice was
    /// about can be checked by someone who already knows that person.
    subject_hash: String,
    disabled_at: String,
    received_at: String,
    due_at: String,
    state: String,
    #[allow(dead_code)]
    expire_at: DateTime,
}

impl Row {
    fn due(self) -> Option<DueAccountNotice> {
        let stamped = |stamp: &str| layer2_core::seconds_from_rfc3339(stamp).is_some();
        let subject = SubjectId::new(self.subject?);
        let whole = self.document_schema_version == SCHEMA_VERSION
            && self.state == PENDING
            && self.subject_hash == subject_hash(&subject)
            && [&self.disabled_at, &self.received_at, &self.due_at]
                .into_iter()
                .all(|stamp| stamped(stamp));
        whole.then_some(DueAccountNotice {
            notice: AccountDisableNotice {
                notice_id: self.id,
                subject,
                disabled_at: self.disabled_at,
            },
            received_at: self.received_at,
        })
    }
}

fn unavailable(_: mongodb::error::Error) -> AccountNoticesUnavailable {
    AccountNoticesUnavailable
}

/// Gives a document that does not exist yet everything a notice has, and
/// changes nothing in one that does: a notice delivered again must not
/// bring back the person a finished one has forgotten.
///
/// Every field is worked out from the document as it was found, so the
/// test for a new one holds for all of them.
fn founded(notice: &AccountDisableNotice) -> Vec<Document> {
    let new = doc! {"$eq":[{"$type":"$document_schema_version"},"missing"]};
    let once = |field: &str, value: Bson| doc! {"$cond":[new.clone(),value,format!("${field}")]};
    let literal = |value: &str| Bson::Document(doc! {"$literal":value});
    let now = Bson::Document(server_now());
    let expiry = doc! {"$dateAdd":{"startDate":"$$NOW","unit":"second","amount":KEPT_SECONDS}};
    vec![doc! {"$set":{
        "subject":{"$cond":[new.clone(),literal(notice.subject.as_str()),
            {"$ifNull":["$subject","$$REMOVE"]}]},
        "subject_hash":once("subject_hash",literal(&subject_hash(&notice.subject))),
        "disabled_at":once("disabled_at",literal(&notice.disabled_at)),
        "received_at":once("received_at",now.clone()),
        "due_at":once("due_at",now),
        "state":once("state",PENDING.into()),
        "expire_at":once("expire_at",expiry.into()),
        "document_schema_version":once("document_schema_version",SCHEMA_VERSION.into()),
    }}]
}

pub(crate) struct MongoAccountNoticeStore {
    database: Database,
    rows: Collection<Document>,
}

impl MongoAccountNoticeStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            database: database.clone(),
            rows: majority_collection(database, COLLECTION),
        }
    }

    async fn now(&self) -> Result<String, AccountNoticesUnavailable> {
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
            .ok_or(AccountNoticesUnavailable)
    }
}

#[async_trait::async_trait]
impl AccountNoticeStore for MongoAccountNoticeStore {
    async fn record(
        &self,
        notice: &AccountDisableNotice,
    ) -> Result<bool, AccountNoticesUnavailable> {
        if layer2_core::seconds_from_rfc3339(&notice.disabled_at).is_none() {
            return Err(AccountNoticesUnavailable);
        }
        for _ in 0..ATTEMPTS {
            // Acknowledged by a majority either way: a notice that was
            // already there is acknowledged only once it is durable too.
            let written = self
                .rows
                .update_one(doc! {"_id":&notice.notice_id}, founded(notice))
                .upsert(true)
                .await;
            match written {
                Ok(written) => return Ok(written.upserted_id.is_some()),
                // Another delivery of this notice created it first.
                Err(error) if super::sandbox_mongo::is_duplicate_key(&error) => continue,
                Err(_) => return Err(AccountNoticesUnavailable),
            }
        }
        Err(AccountNoticesUnavailable)
    }

    async fn due(&self, limit: usize) -> Result<Vec<DueAccountNotice>, AccountNoticesUnavailable> {
        let now = self.now().await?;
        let limit = i64::try_from(limit).map_err(|_| AccountNoticesUnavailable)?;
        let mut rows = self
            .rows
            .find(doc! {"state":PENDING,"due_at":{"$lte":now}})
            .sort(doc! {"due_at":1,"_id":1})
            .limit(limit)
            .await
            .map_err(unavailable)?;
        let mut due = Vec::new();
        let mut unreadable = 0_u64;
        while let Some(row) = rows.try_next().await.map_err(unavailable)? {
            let row = mongodb::bson::deserialize_from_document::<Row>(row).ok();
            match row.and_then(Row::due) {
                Some(row) => due.push(row),
                None => unreadable += 1,
            }
        }
        if unreadable > 0 {
            // Left as it is. It ends nothing, and is removed at its deadline.
            metrics::counter!("cma_account_notices_unreadable_total").increment(unreadable);
            tracing::warn!(parent: None, unreadable, "account notices could not be read");
        }
        Ok(due)
    }

    async fn put_off(&self, notice_id: &str, until: &str) -> Result<(), AccountNoticesUnavailable> {
        if layer2_core::seconds_from_rfc3339(until).is_none() {
            return Err(AccountNoticesUnavailable);
        }
        self.rows
            .update_one(
                doc! {"_id":notice_id,"state":PENDING},
                doc! {"$set":{"due_at":until}},
            )
            .await
            .map(|_| ())
            .map_err(unavailable)
    }

    async fn finish(&self, notice_id: &str) -> Result<(), AccountNoticesUnavailable> {
        self.rows
            .update_one(
                doc! {"_id":notice_id},
                doc! {"$set":{"state":FINISHED},"$unset":{"subject":""}},
            )
            .await
            .map(|_| ())
            .map_err(unavailable)
    }
}

fn authorized(status: &Document, database: &str) -> Result<(), &'static str> {
    let required = doc! {"privileges":[
    {"resource":{"db":database,"collection":COLLECTION},"actions":ACTIONS.to_vec()}]};
    cma_service_auth::mongodb_authority::verify_shared_schema(status, database, &required)
        .map_err(|_| "account notice authority is incomplete")
}

/// The schema step has completed and this credential can use what it
/// created.
pub(super) async fn ready(database: &Database) -> Result<(), &'static str> {
    if !super::migrations::account_notices::inspect(database)
        .await?
        .is_empty()
    {
        return Err("account notice schema must be migrated");
    }
    let status = database
        .run_command(doc! {"connectionStatus":1,"showPrivileges":true})
        .await
        .map_err(|_| "account notice authority unavailable")?;
    authorized(&status, database.name())
}

impl MongoSandboxStore {
    /// With the switch on, refuse to serve before notices can be recorded:
    /// one that is acknowledged and not kept is never sent again.
    pub(crate) async fn require_account_notices(&self, enabled: bool) -> Result<(), &'static str> {
        if enabled {
            ready(&self.guild_share_database()).await?;
        }
        Ok(())
    }

    pub(crate) fn account_notices(&self) -> MongoAccountNoticeStore {
        MongoAccountNoticeStore::handles(&self.guild_share_database())
    }
}

#[cfg(test)]
#[path = "account_notices_mongo_tests.rs"]
mod mongo_tests;
#[cfg(test)]
#[path = "account_notices_tests.rs"]
mod tests;
