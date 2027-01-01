//! Store queries for retained resource revocations.

use bson::{doc, Document};
use cma_runtime_wire::resource_execution_protocol::Digest;

use crate::{revocations::ExecutionResult, rules::pending_revocation_plan};

pub struct PendingRevocationQuery {
    pub filter: Document,
    pub sort: Document,
    pub limit: i64,
}

/// Plan the pending page using the stored operation ID as the exclusive cursor.
// formal: blocked — Encode the pending filter, cursor and sort. | bson::Document and bson::doc! | pending_revocation_plan proves the exact filter keys, exclusive cursor, sort, and limit. | revocation_store::pending_queries_preserve_phase_cursor_and_limit
pub fn pending_revocation_query(
    after: Option<&Digest>,
    limit: u32,
) -> ExecutionResult<PendingRevocationQuery> {
    let plan = pending_revocation_plan(after, limit)?;
    let mut filter = doc! {(plan.phase.0): plan.phase.1};
    if let Some((field, comparison, key)) = plan.after {
        filter.insert(field, doc! {(comparison): key.as_str()});
    }
    Ok(PendingRevocationQuery {
        filter,
        sort: doc! {(plan.sort.0): plan.sort.1},
        limit: plan.limit,
    })
}
