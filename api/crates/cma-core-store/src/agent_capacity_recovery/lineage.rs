//! Every child of a Sandbox, read in the snapshot that also captures its log evidence.

use super::{
    lineage_bounds::{recovery_lineage_budget_step, recovery_lineage_page, LineagePage},
    lineage_cursor::recovery_lineage_cursor_advances,
};
use crate::{
    agent_log_segments::{transaction_scope::TransactionScope, TransactionLogError},
    workspaces::read_workspace,
    CoreStore,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, Workspace};
use layer2_core::SandboxId;
use mongodb::{
    bson::{doc, Document},
    Collection,
};

const PAGE: u32 = 128;
// Both bounds apply to the whole child set, across every page. A caller gets the
// complete set or an error before it can use any child for a mutation.
const MAX_CHILDREN: usize = 512;
const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Read every Agent of the Sandbox with the row reader of the caller.
// formal: blocked — Read the bounded Agent set of one Sandbox. | MongoDB driver and the row reader of the caller | Decided by agent_capacity_recovery::lineage_bounds::recovery_lineage_page, agent_capacity_recovery::lineage_bounds::recovery_lineage_budget_step and agent_capacity_recovery::lineage_cursor::recovery_lineage_cursor_advances. | recovery_children::every_page_is_read_in_key_order
pub async fn agents(
    store: &CoreStore,
    id: &SandboxId,
    scope: &mut TransactionScope<'_>,
    read_agent: fn(&Document) -> Result<Agent, SandboxStoreError>,
) -> Result<Vec<Agent>, TransactionLogError> {
    rows(&store.agents(), id, scope, read_agent).await
}

/// Read every Workspace of the Sandbox.
// formal: blocked — Read the bounded Workspace set of one Sandbox. | MongoDB driver | Decided by agent_capacity_recovery::lineage_bounds::recovery_lineage_page, agent_capacity_recovery::lineage_bounds::recovery_lineage_budget_step and agent_capacity_recovery::lineage_cursor::recovery_lineage_cursor_advances. | recovery_children::a_set_over_its_bounds_is_refused
pub async fn workspaces(
    store: &CoreStore,
    id: &SandboxId,
    scope: &mut TransactionScope<'_>,
) -> Result<Vec<Workspace>, TransactionLogError> {
    rows(&store.workspace_rows(), id, scope, read_workspace).await
}

// formal: blocked — Read page after page, and check each row before it is decoded. | MongoDB driver and the row reader of the caller | The two steps below decide on the page and on each row. | recovery_children::a_key_out_of_order_is_a_conflict
async fn rows<T>(
    collection: &Collection<Document>,
    id: &SandboxId,
    scope: &mut TransactionScope<'_>,
    decode: fn(&Document) -> Result<T, SandboxStoreError>,
) -> Result<Vec<T>, TransactionLogError> {
    let mut rows = Vec::new();
    let mut read = ReadChildren::default();
    loop {
        let page = scope
            .find_page(collection, read.filter(id), doc! {"_id": 1}, PAGE)
            .await
            .map_err(TransactionLogError::Driver)?;
        let last = last_page(page.len())?;
        for row in page {
            read.accept(&row)?;
            rows.push(decode(&row)?);
        }
        if last {
            return Ok(rows);
        }
    }
}

// formal: core — Stop after a page below the limit and refuse one above it. | Layer 2 store error | Pass the row count of the page and its fixed limit. | agent_capacity_recovery::lineage_bounds::recovery_lineage_page
fn last_page(rows: usize) -> Result<bool, SandboxStoreError> {
    match recovery_lineage_page(rows, PAGE as usize) {
        LineagePage::Complete => Ok(true),
        LineagePage::Continue => Ok(false),
        LineagePage::Oversized => Err(SandboxStoreError::Conflict),
    }
}

/// The rows, their bytes and the last key of every page read so far.
#[derive(Default)]
struct ReadChildren {
    count: usize,
    bytes: usize,
    after: Option<String>,
}

impl ReadChildren {
    // formal: blocked — Select the children after the last key. | BSON document builder | The Sandbox and the last key are copied into the query. | recovery_children::every_page_is_read_in_key_order
    fn filter(&self, id: &SandboxId) -> Document {
        let mut filter = doc! {"sandbox_id": id.as_str()};
        if let Some(after) = &self.after {
            filter.insert("_id", doc! {"$gt": after});
        }
        filter
    }

    // formal: core — Charge the row, then require a key after the last one. | BSON encoder | Measure the encoded row and borrow both keys. Also decided by agent_capacity_recovery::lineage_cursor::recovery_lineage_cursor_advances. | agent_capacity_recovery::lineage_bounds::recovery_lineage_budget_step
    fn accept(&mut self, row: &Document) -> Result<(), SandboxStoreError> {
        let bytes = mongodb::bson::serialize_to_vec(row)
            .map_err(|_| SandboxStoreError::Conflict)?
            .len();
        let Some((count, total)) =
            recovery_lineage_budget_step(self.count, self.bytes, bytes, MAX_CHILDREN, MAX_BYTES)
        else {
            return Err(SandboxStoreError::Unavailable(
                "child enumeration exceeds its total count or BSON byte budget".into(),
            ));
        };
        let Ok(key) = row.get_str("_id") else {
            return Err(SandboxStoreError::Conflict);
        };
        if !recovery_lineage_cursor_advances(
            self.after.as_deref().map(str::as_bytes),
            key.as_bytes(),
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        (self.count, self.bytes, self.after) = (count, total, Some(key.to_owned()));
        Ok(())
    }
}
