use layer2_core::{
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandLedgerError},
        store::Page,
    },
    AgentId, SubjectId,
};
use mongodb::bson::Document;

use super::{command_requires_review, reconcile_park, records, MongoSandboxStore};

#[cfg(test)]
pub(in crate::store) use cma_core_store::agent_commands::command_review::INDEX;
pub(in crate::store) use cma_core_store::agent_commands::command_review::{index, startup_index};

pub(super) async fn page(
    store: &MongoSandboxStore,
    agent: &AgentId,
    owner: &SubjectId,
    after: u64,
    limit: usize,
) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
    let rows = store
        .core()
        .read_owner_command_review_page(agent, owner, after, limit)
        .await?;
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
