//! Store queries for retained resource revocations.

use bson::{doc, Document};
use cma_runtime_wire::resource_execution_protocol::Digest;

use crate::{revocations::ExecutionResult, rules::pending_revocation_bounds};

pub struct PendingRevocationQuery {
    pub filter: Document,
    pub sort: Document,
    pub limit: i64,
}

/// Plan the pending page using the stored operation ID as the exclusive cursor.
// formal: blocked — Encode the pending filter, cursor and sort. | bson::Document and bson::doc! | pending_revocation_bounds proves the exact refusal, limit and optional cursor. | revocation_store::pending_queries_preserve_phase_cursor_and_limit
pub fn pending_revocation_query(
    after: Option<&Digest>,
    limit: u32,
) -> ExecutionResult<PendingRevocationQuery> {
    let (after, limit) = pending_revocation_bounds(after, limit)?;
    let mut filter = doc! {"phase":"pending"};
    if let Some(after) = after {
        filter.insert("_id", doc! {"$gt":after.as_str()});
    }
    Ok(PendingRevocationQuery {
        filter,
        sort: doc! {"_id":1},
        limit,
    })
}
