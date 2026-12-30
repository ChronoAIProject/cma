//! Query and project the retained, owner-qualified command review page.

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
    Collection, IndexModel,
};

use crate::command_records;

pub mod rules;

use rules::{exact_operation, resume, scan};

pub const INDEX: &str = "agent_command_dispatched_owner_review";
const OWNER: &str = "record.receipt.envelope.owner.subject";

// formal: blocked — mongodb::bson::doc! materializes the fixed compound index.
pub fn index(marker: &str) -> Document {
    doc! {
        "name": INDEX,
        "key": index_keys(),
        "partialFilterExpression": candidates(marker),
    }
}

// formal: blocked — mongodb::IndexModel builds the unchanged driver index options.
pub fn startup_index(marker: &str) -> IndexModel {
    IndexModel::builder()
        .keys(index_keys())
        .options(
            IndexOptions::builder()
                .name(INDEX.to_owned())
                .partial_filter_expression(candidates(marker))
                .build(),
        )
        .build()
}

// formal: blocked — mongodb::bson::doc! encodes the fixed index key order.
fn index_keys() -> Document {
    doc! {"agent_id": 1, OWNER: 1, "agent_order": 1}
}

// formal: blocked — mongodb::bson::doc! encodes the retained marker fields.
fn candidates(marker: &str) -> Document {
    doc! {
        "record.receipt.envelope.owner.kind": "person",
        "status": command_records::dispatched_status_filter(),
        "response_id": {"$type": "string"},
        format!("{marker}.version"): 1,
        format!("{marker}.parked"): true,
        format!("{marker}.reason"): "invalid_evidence",
    }
}

pub struct ReviewPage<'a> {
    pub marker: &'a str,
    pub schema_version: i64,
    pub agent: &'a AgentId,
    pub owner: &'a SubjectId,
    pub after: u64,
    pub limit: usize,
}

// formal: core — Read one bounded page with the existing index, then project its verified cursor. | command_review_page::rules::scan
pub async fn page(
    collection: &Collection<Document>,
    request: ReviewPage<'_>,
    requires_review: impl Fn(&AdmittedAgentCommand, &Document) -> bool,
) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
    let ReviewPage {
        marker,
        schema_version,
        agent,
        owner,
        after,
        limit,
    } = request;
    let (after, read_limit) =
        scan(MAX_COMMAND_REVIEW_PAGE as u16, limit, after).ok_or(CommandLedgerError::Invalid)?;
    let mut filter = candidates(marker);
    filter.insert("agent_id", agent.as_str());
    filter.insert(OWNER, owner.as_str());
    filter.insert("agent_order", doc! {"$gt": after});
    let rows: Vec<Document> = collection
        .find(filter)
        .sort(doc! {"agent_order": 1})
        .hint(Hint::Name(INDEX.into()))
        .limit(read_limit)
        .max_time(Duration::from_secs(1))
        .read_concern(ReadConcern::majority())
        .selection_criteria(ReadPreference::Primary.into())
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?
        .try_collect()
        .await
        .map_err(|_| CommandLedgerError::Unavailable)?;
    project_page(&rows, limit, |row| {
        let record = command_records::read(row, schema_version)?;
        let order = record.receipt.agent_order;
        let selected = requires_review(&record, row) && operation_matches(&record, row, marker);
        Ok::<_, CommandLedgerError>((order, selected.then_some(record)))
    })
}

// formal: core — The resume coordinate is the last examined row even if it was filtered out. | command_review_page::rules::resume
pub fn project_page<T, E>(
    rows: &[Document],
    limit: usize,
    mut project: impl FnMut(&Document) -> Result<(u64, Option<T>), E>,
) -> Result<Page<T>, E> {
    let mut last_order = None;
    let mut items = Vec::new();
    for row in rows.iter().take(limit) {
        let (order, item) = project(row)?;
        last_order = Some(order);
        items.extend(item);
    }
    Ok(Page {
        items,
        next: resume(rows.len(), limit, last_order).map(|order| order.to_string()),
    })
}

// formal: core — Compare the existing BSON marker with the command's exact dispatch operation. | command_review_page::rules::exact_operation
fn operation_matches(record: &AdmittedAgentCommand, row: &Document, marker: &str) -> bool {
    let operation = row
        .get_document(marker)
        .ok()
        .and_then(|marker| marker.get_i64("operation_sequence").ok());
    let dispatch = record
        .work
        .dispatch
        .as_ref()
        .map(|dispatch| dispatch.operation_sequence);
    exact_operation(operation, dispatch)
}
