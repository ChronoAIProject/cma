use std::time::Duration;

use futures_util::TryStreamExt;
use layer2_core::{
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandLedgerError, MAX_COMMAND_REVIEW_PAGE},
        store::Page,
    },
    AgentId, SubjectId,
};
use mongodb::{
    bson::{doc, Document},
    options::{Hint, IndexOptions, ReadConcern, ReadPreference},
    IndexModel,
};

use super::command_review_bounds::review_page_bounds;
use super::{reconciliation_park, records};
use crate::{
    stored_value::{self, StoredNull, StoredValue},
    CoreStore,
};

#[doc(hidden)]
pub mod rules;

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

// formal: core — Select the commands that the review index holds. | BSON | Render the conditions of the rule on the command and its reconciliation marker. | agent_commands::command_review::rules::review_candidates
fn candidates() -> Document {
    let marker = RECONCILIATION_MARKER;
    let rule = rules::review_candidates();
    let (status, member, statuses) = rule.status;
    let (response, type_of, text) = rule.response;
    doc! {
        (rule.owner_kind.0): rule.owner_kind.1,
        (status): {(member): statuses},
        (response): {(type_of): text},
        format!("{marker}.{}", rule.version.0): rule.version.1,
        format!("{marker}.{}", rule.parked.0): rule.parked.1,
        format!("{marker}.{}", rule.reason.0): rule.reason.1,
    }
}

impl CoreStore {
    // formal: core — Apply the bounded owner review plan to the original Mongo query. | MongoDB cursor | Encode the signed cursor in the filter and pass the lookahead to the query limit. | agent_commands::command_review_bounds::review_page_bounds
    pub async fn read_owner_command_review_page(
        &self,
        agent: &AgentId,
        owner: &SubjectId,
        after: u64,
        limit: usize,
    ) -> Result<Vec<Document>, CommandLedgerError> {
        let (after, lookahead) = review_page_bounds(after, limit, MAX_COMMAND_REVIEW_PAGE)
            .ok_or(CommandLedgerError::Invalid)?;
        let mut filter = candidates();
        filter.insert("agent_id", agent.as_str());
        filter.insert(OWNER, owner.as_str());
        filter.insert("agent_order", doc! {"$gt": after});
        self.command_rows()
            .find(filter)
            .sort(doc! {"agent_order": 1})
            .hint(Hint::Name(INDEX.into()))
            .limit(lookahead)
            .max_time(Duration::from_secs(1))
            .read_concern(ReadConcern::majority())
            .selection_criteria(ReadPreference::Primary.into())
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
            .try_collect()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)
    }

    // formal: core — Decode the original review page and keep its observed cursor. | MongoDB cursor | Use the same owner's index plan; row selection and the inspected prefix have their own rules. | agent_commands::command_review::rules::resume
    pub async fn owner_command_review_page(
        &self,
        agent: &AgentId,
        owner: &SubjectId,
        after: u64,
        limit: usize,
    ) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
        let rows = self
            .read_owner_command_review_page(agent, owner, after, limit)
            .await?;
        project_page(&rows, limit, review_row)
    }
}

// formal: core — Select a decoded row only when it requires review, and keep its order either way. | Typed record and BSON | Decode first, refuse malformed review evidence and include only the exact eligible operation. | agent_commands::command_review::rules::eligible
fn review_row(row: &Document) -> Result<(u64, Option<AdmittedAgentCommand>), CommandLedgerError> {
    let record = records::read(row)?;
    let order = record.receipt.agent_order;
    let eligible = command_requires_review(&record, row);
    let exact = exact_operation(&record, row)?;
    Ok((order, (eligible && exact).then_some(record)))
}

// formal: core — Review only an active, dispatched command marked for inspection. | Typed record and BSON | Use the response terminal rule and the current persisted disposition. | agent_commands::command_review::rules::eligible
pub fn command_requires_review(command: &AdmittedAgentCommand, row: &Document) -> bool {
    let terminal = command.status.is_terminal();
    let dispatched = command.work.dispatch.is_some();
    let marked = reconciliation_park::requires_review(row);
    rules::eligible(terminal, dispatched, marked)
}

// formal: core — Preserve the cursor of the last examined row even if filtered out. | Decoded record | Process the inspected rows in order, returning the first decode failure. | agent_commands::command_review::rules::resume
pub fn project_page<T, E>(
    rows: &[Document],
    limit: usize,
    mut project: impl FnMut(&Document) -> Result<(u64, Option<T>), E>,
) -> Result<Page<T>, E> {
    let mut last_order = None;
    let mut items = Vec::new();
    for row in inspected_rows(rows, limit) {
        let (order, item) = project(row)?;
        last_order = Some(order);
        items.extend(item);
    }
    Ok(Page {
        items,
        next: rules::resume(rows.len(), limit, last_order).map(|order| order.to_string()),
    })
}

// formal: core — Inspect only the requested prefix of the rows that were read. | Slice | Take the counted rows from the start in their original order. | agent_commands::command_review::rules::scan_count
fn inspected_rows(rows: &[Document], limit: usize) -> &[Document] {
    &rows[..rules::scan_count(rows.len(), limit)]
}

// formal: core — Require the persisted marker and command dispatch to name the same operation. | BSON Document | Read the original signed marker and exact observed dispatch. | agent_commands::command_review::rules::exact_operation
fn exact_operation(
    record: &AdmittedAgentCommand,
    row: &Document,
) -> Result<bool, CommandLedgerError> {
    let parked = match stored_value::document(row.get(RECONCILIATION_MARKER), StoredNull::IsMalformed) {
        StoredValue::Absent => StoredValue::Absent,
        StoredValue::Present(marker) => {
            stored_value::int64(marker.get("operation_sequence"), StoredNull::IsMalformed)
        }
        StoredValue::Malformed => StoredValue::Malformed,
    };
    let dispatched = record
        .work
        .dispatch
        .as_ref()
        .map(|dispatch| dispatch.operation_sequence);
    rules::exact_operation(parked, dispatched).map_err(|()| CommandLedgerError::Corrupt)
}
