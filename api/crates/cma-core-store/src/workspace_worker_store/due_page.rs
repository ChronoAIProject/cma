//! Read one page of the due Workspaces in their due order.

use futures_util::{future::BoxFuture, TryStreamExt as _};
use layer2_core::ids::WorkspaceId;
use layer2_core::sandbox::store::{SandboxStoreError, MAX_PAGE_SIZE};
use mongodb::bson::{doc, Bson, Document};

use super::scoped_evidence::after_workspace;
use crate::work_schema::envelope::query;
use crate::{CoreStore, DOCUMENT_SCHEMA_VERSION};

/// The due time and the ID of the last row of a full page.
pub type DueKey = (String, WorkspaceId);
pub type DueWorkPage = (Vec<WorkspaceId>, Option<DueKey>);

/// What the application knows about a collection without pending work.
pub trait EmptyDiscovery: Sync {
    fn is_known_empty(&self) -> BoxFuture<'_, bool>;
    fn observed(&self, empty: bool);
}

pub fn due_page_filter(now: &str, after: Option<&DueKey>) -> Document {
    let mut filter = query(doc! {
        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        "work_pending": true,
        "work_ready_at": { "$lte": now },
        "$or": [
            { "work_lease_expires_at": Bson::Null },
            { "work_lease_expires_at": { "$lte": now } },
        ],
    });
    if let Some((ready_at, id)) = after {
        filter = after_workspace(filter, ready_at, id.as_str());
    }
    filter
}

pub async fn due_workspace_page<E: EmptyDiscovery>(
    store: &CoreStore,
    discovery: &E,
    now: &str,
    after: Option<&DueKey>,
    limit: u16,
) -> Result<DueWorkPage, SandboxStoreError> {
    if limit == 0 || limit > MAX_PAGE_SIZE {
        return Err(SandboxStoreError::InvalidPage);
    }
    if after.is_none() && discovery.is_known_empty().await {
        return Ok((Vec::new(), None));
    }
    let filter = due_page_filter(now, after);
    let mut cursor = store
        .workspace_rows()
        .find(filter)
        .projection(doc! { "_id": 1, "work_ready_at": 1 })
        .sort(doc! { "work_ready_at": 1, "_id": 1 })
        .limit(i64::from(limit))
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
        if ids.len() + 1 == usize::from(limit) {
            let ready_at = document
                .get_str("work_ready_at")
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            next = Some((ready_at.to_owned(), id.clone()));
        }
        ids.push(id);
    }
    if after.is_none() {
        discovery.observed(ids.is_empty());
    }
    Ok((ids, next))
}

fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
