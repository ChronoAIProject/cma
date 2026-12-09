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

use super::{command_requires_review, reconcile_park, records, MongoSandboxStore};

pub(in crate::store) const INDEX: &str = "agent_command_dispatched_owner_review";
const OWNER: &str = "record.receipt.envelope.owner.subject";

pub(in crate::store) fn index() -> Document {
    doc! {
        "name": INDEX,
        "key": index_keys(),
        "partialFilterExpression": candidates(),
    }
}

pub(super) fn startup_index() -> IndexModel {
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

fn index_keys() -> Document {
    doc! {"agent_id": 1, OWNER: 1, "agent_order": 1}
}

fn candidates() -> Document {
    let marker = reconcile_park::FIELD;
    doc! {
        "record.receipt.envelope.owner.kind": "person",
        "status": records::dispatched_status_filter(),
        "response_id": {"$type": "string"},
        format!("{marker}.version"): 1,
        format!("{marker}.parked"): true,
        format!("{marker}.reason"): "invalid_evidence",
    }
}

pub(super) async fn page(
    store: &MongoSandboxStore,
    agent: &AgentId,
    owner: &SubjectId,
    after: u64,
    limit: usize,
) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
    if !(1..=MAX_COMMAND_REVIEW_PAGE).contains(&limit) {
        return Err(CommandLedgerError::Invalid);
    }
    let after = i64::try_from(after).map_err(|_| CommandLedgerError::Invalid)?;
    let mut filter = candidates();
    filter.insert("agent_id", agent.as_str());
    filter.insert(OWNER, owner.as_str());
    filter.insert("agent_order", doc! {"$gt": after});
    let rows: Vec<Document> = store
        .agent_commands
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
        .map_err(|_| CommandLedgerError::Unavailable)?;
    project_page(rows, limit)
}

fn project_page(
    rows: Vec<Document>,
    limit: usize,
) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
    let has_next = rows.len() > limit;
    let mut last_order = None;
    let mut items = Vec::new();
    for row in rows.iter().take(limit) {
        let record = records::read(row)?;
        last_order = Some(record.receipt.agent_order);
        if command_requires_review(&record, row) && exact_operation(&record, row) {
            items.push(record);
        }
    }
    Ok(Page {
        items,
        next: last_order
            .filter(|_| has_next)
            .map(|order| order.to_string()),
    })
}

fn exact_operation(record: &AdmittedAgentCommand, row: &Document) -> bool {
    let operation = row
        .get_document(reconcile_park::FIELD)
        .ok()
        .and_then(|marker| marker.get_i64("operation_sequence").ok())
        .and_then(|sequence| u64::try_from(sequence).ok());
    operation.is_some()
        && operation
            == record
                .work
                .dispatch
                .as_ref()
                .map(|dispatch| dispatch.operation_sequence)
}
