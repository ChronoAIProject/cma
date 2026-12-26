//! What the ending rounds read and write. Every scan is served by an index
//! that holds only the records it is for, so with no grant in the state it
//! asks about a scan reads nothing. Every write names the state it expects.
use futures_util::TryStreamExt;
use layer2_core::guild_shares::{
    launch::{
        GuildArchiveTodo, GuildArchiveTodoStore, GuildLaunchEndPhase, GuildLaunchEndReason,
        GuildLaunchEndingStore, GuildLaunchGrant, GuildLaunchGrantId, GuildLaunchGrantState,
        GuildLaunchScan, GuildLaunchUse, ARCHIVE_TODO_STATE,
    },
    GuildShareError, GuildShareId,
};
use mongodb::{
    bson::{deserialize_from_document, doc, DateTime, Document},
    Collection, Database,
};

use super::{ending, stored, unavailable, uses::UseRecord, Record, ARCHIVE_TODOS, GRANTS, USES};
use crate::store::durability::majority_collection;

const TODO_SCHEMA_VERSION: i64 = 1;

pub(crate) struct MongoGuildLaunchEndingStore {
    grants: Collection<Document>,
    uses: Collection<Document>,
    todos: Collection<Document>,
}

impl MongoGuildLaunchEndingStore {
    pub(crate) fn handles(database: &Database) -> Self {
        Self {
            grants: majority_collection(database, GRANTS),
            uses: majority_collection(database, USES),
            todos: majority_collection(database, ARCHIVE_TODOS),
        }
    }
}

fn grant(row: Document) -> Option<GuildLaunchGrant> {
    deserialize_from_document::<Record>(row).ok()?.decode().ok()
}

fn open_use(row: Document) -> Option<GuildLaunchUse> {
    deserialize_from_document::<UseRecord>(row)
        .ok()?
        .decode()
        .ok()
}

/// A notice as `owe` wrote it. One written any other way is not acted on.
fn notice(row: Document) -> Option<GuildArchiveTodo> {
    let text = |name: &str| row.get_str(name).ok().map(str::to_owned);
    if row.get_i64("document_schema_version").ok()? != TODO_SCHEMA_VERSION
        || row.get_str("state").ok()? != ARCHIVE_TODO_STATE
    {
        return None;
    }
    let expires = row.get_datetime("expire_at").ok()?.to_system_time();
    Some(GuildArchiveTodo {
        grant_id: GuildLaunchGrantId(text("_id")?),
        share_id: GuildShareId(text("share_id")?),
        guild_workspace_id: text("guild_workspace_id")?,
        owed_at: text("owed_at")?,
        expires_at: layer2_core::rfc3339_at(expires),
    })
}

/// One page of the records `filter` selects, in the order of the text field
/// `key`. Records are decoded one at a time: one that cannot be read is
/// counted and the page goes on.
async fn page<T>(
    records: &Collection<Document>,
    mut filter: Document,
    key: &str,
    after: Option<&str>,
    limit: usize,
    decode: fn(Document) -> Option<T>,
) -> Result<GuildLaunchScan<T>, GuildShareError> {
    filter.insert(key, doc! {"$gt":after.unwrap_or_default()});
    let mut cursor = records
        .find(filter)
        .sort(doc! {key:1})
        .limit(i64::try_from(limit).map_err(|_| GuildShareError::Unavailable)?)
        .await
        .map_err(unavailable)?;
    let mut scan = GuildLaunchScan {
        rows: Vec::new(),
        unreadable: 0,
        next: None,
    };
    let mut seen = 0;
    while let Some(row) = cursor.try_next().await.map_err(unavailable)? {
        seen += 1;
        scan.next = row.get_str(key).ok().map(str::to_owned);
        match decode(row) {
            Some(row) => scan.rows.push(row),
            None => scan.unreadable += 1,
        }
    }
    if seen < limit {
        // The end was reached: the next round starts over.
        scan.next = None;
    }
    Ok(scan)
}

#[async_trait::async_trait]
impl GuildLaunchEndingStore for MongoGuildLaunchEndingStore {
    async fn stopping(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError> {
        let stopping = doc! {"end.phase":GuildLaunchEndPhase::Stopping.as_str()};
        page(&self.grants, stopping, "_id", after, limit, grant).await
    }

    async fn active(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchGrant>, GuildShareError> {
        let active = doc! {"state":GuildLaunchGrantState::Active.as_str()};
        page(&self.grants, active, "share_id", after, limit, grant).await
    }

    async fn open_uses(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildLaunchUse>, GuildShareError> {
        page(
            &self.uses,
            doc! {"open":true},
            "share_id",
            after,
            limit,
            open_use,
        )
        .await
    }

    async fn exhaust(&self, grant: &GuildLaunchGrant, total: u32) -> Result<(), GuildShareError> {
        // Anything admitted since the grant was read moved its fence.
        self.grants
            .update_one(
                doc! {"_id":grant.grant_id.as_str(),
                "state":GuildLaunchGrantState::Active.as_str(),
                "admission_fence":stored(grant.admission_fence)?,
                "used_total":{"$gte":i64::from(total)}},
                ending(GuildLaunchEndReason::Exhausted),
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn owe(&self, todo: &GuildArchiveTodo) -> Result<(), GuildShareError> {
        let expire_at = DateTime::parse_rfc3339_str(&todo.expires_at)
            .map_err(|_| GuildShareError::Unavailable)?;
        // The grant's id is the notice's id, so a grant has one notice.
        self.todos
            .update_one(
                doc! {"_id":todo.grant_id.as_str()},
                doc! {"$setOnInsert":{"document_schema_version":TODO_SCHEMA_VERSION,
                "share_id":todo.share_id.as_str(),
                "guild_workspace_id":&todo.guild_workspace_id,
                "state":ARCHIVE_TODO_STATE,"owed_at":&todo.owed_at,"expire_at":expire_at}},
            )
            .upsert(true)
            .await
            .map_err(unavailable)?;
        Ok(())
    }

    async fn finish(&self, id: &GuildLaunchGrantId) -> Result<(), GuildShareError> {
        self.grants
            .update_one(
                doc! {"_id":id.as_str(),"end.phase":GuildLaunchEndPhase::Stopping.as_str()},
                doc! {"$set":{"end.phase":GuildLaunchEndPhase::Done.as_str()}},
            )
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl GuildArchiveTodoStore for MongoGuildLaunchEndingStore {
    async fn owed(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<GuildLaunchScan<GuildArchiveTodo>, GuildShareError> {
        page(&self.todos, doc! {}, "_id", after, limit, notice).await
    }

    async fn discharge(&self, id: &GuildLaunchGrantId) -> Result<(), GuildShareError> {
        self.todos
            .delete_one(doc! {"_id":id.as_str()})
            .await
            .map_err(unavailable)?;
        Ok(())
    }
}
