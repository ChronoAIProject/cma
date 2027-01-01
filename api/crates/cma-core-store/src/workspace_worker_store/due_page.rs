//! Read one page of the due Workspaces in their due order.

use futures_util::{future::BoxFuture, TryStreamExt as _};
use layer2_core::ids::WorkspaceId;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use mongodb::bson::{doc, Document};

use super::scoped_evidence::after_workspace;
use super::{encode_lease_expiry, query_rules};
use crate::work_schema::envelope::query;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

pub mod rules;
use rules::{due_page_limit, row_fills_the_page, search_is_empty, search_starts_over};

/// The due time and the ID of the last row of a full page.
pub type DueKey = (String, WorkspaceId);
pub type DueWorkPage = (Vec<WorkspaceId>, Option<DueKey>);

/// What the application knows about a collection without pending work.
pub trait EmptyDiscovery: Sync {
    fn is_known_empty(&self) -> BoxFuture<'_, bool>;
    fn observed(&self, empty: bool);
}

// formal: core — Select unleased and expired work that is due, after the given position. | BSON Document | Render the unscoped fields of the proved query. Also decided by workspace_worker_store::scoped_evidence::rules::cursor_filter. | workspace_worker_store::query_rules::due_lease
pub fn due_page_filter(now: &str, after: Option<&DueKey>) -> Document {
    // An unscoped page has no shard of its own. It uses the other fields of the proved query.
    let due = query_rules::due_lease(DOCUMENT_SCHEMA_VERSION, Vec::new(), now);
    let mut filter = query(doc! {
        "document_schema_version": due.schema,
        "work_pending": due.pending,
        "work_ready_at": { (due.cutoff_comparison): due.ready_through },
        (due.alternative): Vec::from(due.lease_options.map(encode_lease_expiry)),
    });
    if let Some((ready_at, id)) = after {
        filter = after_workspace(filter, ready_at, id.as_str());
    }
    filter
}

// formal: core — Read one page in due order and name the position after a full one. | MongoDB cursor and BSON | Keep the order of the cursor and refuse a row without its ID or due time. Also decided by workspace_worker_store::due_page::rules::search_starts_over, workspace_worker_store::due_page::rules::search_is_empty, workspace_worker_store::due_page::rules::row_fills_the_page, workspace_worker_store::query_rules::due_order. | workspace_worker_store::due_page::rules::due_page_limit
pub async fn due_workspace_page<E: EmptyDiscovery>(
    store: &CoreStore,
    discovery: &E,
    now: &str,
    after: Option<&DueKey>,
    limit: u16,
) -> Result<DueWorkPage, SandboxStoreError> {
    let limit = due_page_limit(limit, MAX_PAGE_SIZE).ok_or(SandboxStoreError::InvalidPage)?;
    let position = after.map(|(ready_at, id)| (ready_at.as_str(), id.as_str()));
    let starts_over = search_starts_over(position);
    let known_empty = if starts_over {
        discovery.is_known_empty().await
    } else {
        false
    };
    if search_is_empty(position, known_empty) {
        return Ok((Vec::new(), None));
    }
    let filter = due_page_filter(now, after);
    let order = query_rules::due_order(limit);
    let mut cursor = store
        .workspace_rows()
        .find(filter)
        .projection(doc! { "_id": 1, "work_ready_at": 1 })
        .sort(doc! { (order.first.0): order.first.1, (order.second.0): order.second.1 })
        .limit(order.limit)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    let mut ids = Vec::new();
    let mut next = None;
    while let Some(document) = cursor.try_next().await.map_err(unavailable)? {
        let id = WorkspaceId(
            document
                .get_str("_id")
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                .to_string(),
        );
        if row_fills_the_page(ids.len(), limit) {
            let ready_at = document
                .get_str("work_ready_at")
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            next = Some((ready_at.to_owned(), id.clone()));
        }
        ids.push(id);
    }
    if starts_over {
        discovery.observed(ids.is_empty());
    }
    Ok((ids, next))
}

// formal: no decision — Report a driver failure with its text.
fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
