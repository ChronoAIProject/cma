//! Ordered MongoDB pages for ordinary Workspace work.

use std::num::NonZeroU16;

use mongodb::bson::{doc, Bson, Document};
use mongodb::{error::Error, Collection, Cursor};

// formal: blocked — Select pending Workspaces due by the given time with no live work lease. | BSON | This filter is interpreted by MongoDB. | workspace_worker_store::workspace_due_page_keeps_the_filter_and_cursor_bounds
pub fn ordinary_due_filter(schema_version: i64, now: &str) -> Document {
    doc! {
        "document_schema_version": schema_version,
        "work_pending": true,
        "work_ready_at": {"$lte": now},
        "$or": [
            {"work_lease_expires_at": Bson::Null},
            {"work_lease_expires_at": {"$lte": now}},
        ],
    }
}

// formal: blocked — Continue strictly after the last ready time and Workspace identity pair. | BSON | MongoDB compares both cursor keys within the supplied selector. | workspace_worker_store::workspace_due_page_keeps_the_filter_and_cursor_bounds
pub fn after_workspace(filter: Document, ready_at: &str, id: &str) -> Document {
    doc! {"$and": [filter, {"$or": [
        {"work_ready_at": {"$gt": ready_at}},
        {"work_ready_at": ready_at, "_id": {"$gt": id}},
    ]}]}
}

// formal: blocked — Read at most the requested number of Workspace identities in ascending due order. | MongoDB driver | The driver applies the projection, sort and limit. | workspace_worker_store::workspace_due_page_preserves_the_recorded_find_and_order
pub async fn find_due_workspace_rows(
    workspaces: &Collection<Document>,
    filter: Document,
    limit: NonZeroU16,
) -> Result<Cursor<Document>, Error> {
    workspaces
        .find(filter)
        .projection(doc! {"_id": 1, "work_ready_at": 1})
        .sort(doc! {"work_ready_at": 1, "_id": 1})
        .limit(i64::from(limit.get()))
        .await
}
