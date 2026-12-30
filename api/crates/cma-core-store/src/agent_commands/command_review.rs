use std::time::Duration;

use futures_util::TryStreamExt;
use layer2_core::{
    sandbox::agent_io::{CommandLedgerError, MAX_COMMAND_REVIEW_PAGE},
    AgentId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    options::{Hint, IndexOptions, ReadConcern, ReadPreference},
    IndexModel,
};

use super::records;
use crate::CoreStore;

pub const RECONCILIATION_MARKER: &str = "command_reconciliation_block_v1";
pub const INDEX: &str = "agent_command_dispatched_owner_review";
const OWNER: &str = "record.receipt.envelope.owner.subject";

// formal: no decision — Publish the fixed review index descriptor.
pub fn index() -> Document {
    doc! {
        "name": INDEX,
        "key": index_keys(),
        "partialFilterExpression": candidates(),
    }
}

// formal: no decision — Build the existing startup index options.
pub fn startup_index() -> IndexModel {
    IndexModel::builder()
        .keys(index_keys())
        .options(
            IndexOptions::builder()
                .name(INDEX.to_owned())
                .partial_filter_expression(candidates())
                .build(),
        )
        .build()
}

// formal: no decision — Preserve the ordered index keys.
fn index_keys() -> Document {
    doc! {"agent_id": 1, OWNER: 1, "agent_order": 1}
}

// formal: no decision — Build the persisted review filter from fixed fields.
fn candidates() -> Document {
    let marker = RECONCILIATION_MARKER;
    doc! {
        "record.receipt.envelope.owner.kind": "person",
        "status": records::dispatched_status_filter(),
        "response_id": {"$type": "string"},
        format!("{marker}.version"): 1,
        format!("{marker}.parked"): true,
        format!("{marker}.reason"): "invalid_evidence",
    }
}

impl CoreStore {
    // formal: blocked — Read the original bounded owner review page. | MongoDB cursor | Preserve the index, options, lookahead and validity checks.
    pub async fn read_owner_command_review_page(
        &self,
        agent: &AgentId,
        owner: &SubjectId,
        after: u64,
        limit: usize,
    ) -> Result<Vec<Document>, CommandLedgerError> {
        if !(1..=MAX_COMMAND_REVIEW_PAGE).contains(&limit) {
            return Err(CommandLedgerError::Invalid);
        }
        let after = i64::try_from(after).map_err(|_| CommandLedgerError::Invalid)?;
        let mut filter = candidates();
        filter.insert("agent_id", agent.as_str());
        filter.insert(OWNER, owner.as_str());
        filter.insert("agent_order", doc! {"$gt": after});
        self.command_rows()
            .find(filter)
            .sort(doc! {"agent_order": 1})
            .hint(Hint::Name(INDEX.into()))
            .limit((limit + 1) as i64)
            .max_time(Duration::from_secs(1))
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .try_collect()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)
    }
}
