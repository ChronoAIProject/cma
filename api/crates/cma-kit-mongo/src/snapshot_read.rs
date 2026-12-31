//! Bounded batch reads at a pinned MongoDB snapshot time.
use mongodb::{
    bson::{doc, Document, Timestamp},
    error::ErrorKind,
    Database,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("snapshot_read_spec.rs");

#[derive(Debug, PartialEq, Eq)]
pub enum SnapshotReadError {
    Expired,
    Unavailable,
    InvalidReply,
}

pub struct Snapshot<'a> {
    database: &'a Database,
    time: Timestamp,
}

impl<'a> Snapshot<'a> {
    // formal: no decision — Retain the supplied database and exact snapshot timestamp.
    pub fn new(database: &'a Database, time: Timestamp) -> Self {
        Self { database, time }
    }

    // formal: blocked — Encode snapshot_page_plan and the opaque driver bound before the awaited read. | backfill::snapshot_page_pins_time_and_preserves_opaque_cursor
    pub async fn page(
        &self,
        collection: &str,
        filter: Document,
        cursor: Option<&Document>,
        limit: i64,
    ) -> Result<Vec<Document>, SnapshotReadError> {
        let page = snapshot_page_plan(cursor);
        let (sort, sort_field, sort_direction) = page.sort;
        let (hint, index_field, index_direction) = page.hint;
        let mut options = doc! {
            (sort): {(sort_field): sort_direction},
            (hint): {(index_field): index_direction},
        };
        // MongoDB comparison predicates bracket by BSON type. The index bound
        // visits all types, including malformed identities that must count.
        // The previous row still matches the same filter at this snapshot.
        if let Some((minimum, cursor, skip, count)) = page.resume {
            options.insert(minimum, cursor.clone());
            options.insert(skip, count);
        }
        self.read(collection, filter, limit, options).await
    }

    // formal: blocked — Read at most one document at the pinned time and return absence for an empty batch. | backfill::snapshot_batch_checks_cursor_shape_bound_and_documents
    pub async fn one(
        &self,
        collection: &str,
        filter: Document,
    ) -> Result<Option<Document>, SnapshotReadError> {
        self.find(collection, filter, 1)
            .await
            .map(|mut rows| rows.pop())
    }

    // formal: blocked — Read a single bounded batch at the caller's pinned time. | backfill::snapshot_batch_checks_cursor_shape_bound_and_documents
    pub async fn find(
        &self,
        collection: &str,
        filter: Document,
        limit: i64,
    ) -> Result<Vec<Document>, SnapshotReadError> {
        self.read(collection, filter, limit, doc! {}).await
    }

    // formal: blocked — Encode snapshot_find_plan and apply snapshot_expired and snapshot_batch_valid to the driver reply. | backfill::snapshot_batch_checks_cursor_shape_bound_and_documents
    async fn read(
        &self,
        collection: &str,
        filter: Document,
        limit: i64,
        options: Document,
    ) -> Result<Vec<Document>, SnapshotReadError> {
        let find = snapshot_find_plan(collection, limit, self.time);
        let (operation, collection) = find.collection;
        let (limit, count) = find.limit;
        let (batch, batch_size) = find.batch;
        let (single, single_batch) = find.single_batch;
        let (deadline, millis) = find.deadline;
        let (concern, level, mode, at_cluster_time, time) = find.snapshot;
        let mut command = doc! {
            (operation): collection,
            (find.filter): filter,
            (limit): count,
            (batch): batch_size,
            (single): single_batch,
            (deadline): millis,
            (concern): {(level): mode, (at_cluster_time): time},
        };
        command.extend(options);
        let reply = self.database.run_command(command).await.map_err(|error| {
            let code = match error.kind.as_ref() {
                ErrorKind::Command(reason) => Some(reason.code),
                _ => None,
            };
            if snapshot_expired(code) {
                SnapshotReadError::Expired
            } else {
                SnapshotReadError::Unavailable
            }
        })?;
        let cursor = reply
            .get_document("cursor")
            .map_err(|_| SnapshotReadError::InvalidReply)?;
        let rows = cursor
            .get_array("firstBatch")
            .map_err(|_| SnapshotReadError::InvalidReply)?;
        if !snapshot_batch_valid(cursor.get_i64("id").ok(), rows.len(), count) {
            return Err(SnapshotReadError::InvalidReply);
        }
        rows.iter()
            .map(|row| {
                row.as_document()
                    .cloned()
                    .ok_or(SnapshotReadError::InvalidReply)
            })
            .collect()
    }
}

/// Rule — A snapshot read accepts only an explicitly closed cursor and at most the requested row count.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures snapshot_batch_rule(cursor_id, rows, limit, valid)))]
pub fn snapshot_batch_valid(cursor_id: Option<i64>, rows: usize, limit: i64) -> bool {
    cursor_id == Some(0) && rows as i128 <= limit as i128
}

/// MongoDB 8.0.13 names this command code SnapshotTooOld.
/// <https://github.com/mongodb/mongo/blob/r8.0.13/src/mongo/base/error_codes.yml>
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const SNAPSHOT_TOO_OLD_CODE: i32 = 239;

/// Rule — A snapshot has expired exactly when the command reports SnapshotTooOld.
#[cfg_attr(verus_keep_ghost, verus_spec(expired => ensures snapshot_expiry_rule(command_code, expired)))]
pub fn snapshot_expired(command_code: Option<i32>) -> bool {
    command_code == Some(SNAPSHOT_TOO_OLD_CODE)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotPage<T> {
    pub sort: (&'static str, &'static str, i32),
    pub hint: (&'static str, &'static str, i32),
    pub resume: Option<(&'static str, T, &'static str, i64)>,
}

/// Traverse the identity index in ascending order and exclude the preceding row.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures snapshot_page_rule(cursor, plan)))]
pub fn snapshot_page_plan<T>(cursor: Option<T>) -> SnapshotPage<T> {
    let mut page = SnapshotPage {
        sort: ("sort", "_id", 1),
        hint: ("hint", "_id", 1),
        resume: None,
    };
    if let Some(bound) = cursor {
        page.resume = Some(("min", bound, "skip", 1));
    }
    page
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct SnapshotFind<'a, T> {
    pub collection: (&'static str, &'a str),
    pub filter: &'static str,
    pub limit: (&'static str, i64),
    pub batch: (&'static str, i64),
    pub single_batch: (&'static str, bool),
    pub deadline: (&'static str, i64),
    pub snapshot: (&'static str, &'static str, &'static str, &'static str, T),
}

/// Set one bounded batch at the supplied snapshot time.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures snapshot_find_rule(collection, limit, time, plan)))]
pub fn snapshot_find_plan<T>(collection: &str, limit: i64, time: T) -> SnapshotFind<'_, T> {
    SnapshotFind {
        collection: ("find", collection),
        filter: "filter",
        limit: ("limit", limit),
        batch: ("batchSize", limit),
        single_batch: ("singleBatch", true),
        deadline: ("maxTimeMS", 5000),
        snapshot: ("readConcern", "level", "snapshot", "atClusterTime", time),
    }
}
