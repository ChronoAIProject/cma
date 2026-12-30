use layer2_core::{
    sandbox::{
        agent_io::{AdmittedAgentCommand, CommandLedgerError},
        store::Page,
    },
    AgentId, SubjectId,
};
use mongodb::{bson::Document, IndexModel};

use cma_core_store::command_review_page as core;

use super::{command_requires_review, reconcile_park, MongoSandboxStore};
use crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;

pub(in crate::store) use core::INDEX;

// formal: core — Export the existing index with its retained marker name. | command_review_page::index
pub(in crate::store) fn index() -> Document {
    core::index(reconcile_park::FIELD)
}

// formal: core — Supply the existing marker name to the driver index builder. | command_review_page::startup_index
pub(super) fn startup_index() -> IndexModel {
    core::startup_index(reconcile_park::FIELD)
}

// formal: core — Supply the owning collection, schema and review marker decoder. | command_review_page::rules::scan
pub(super) async fn page(
    store: &MongoSandboxStore,
    agent: &AgentId,
    owner: &SubjectId,
    after: u64,
    limit: usize,
) -> Result<Page<AdmittedAgentCommand>, CommandLedgerError> {
    core::page(
        &store.agent_commands,
        core::ReviewPage {
            marker: reconcile_park::FIELD,
            schema_version: DOCUMENT_SCHEMA_VERSION,
            agent,
            owner,
            after,
            limit,
        },
        command_requires_review,
    )
    .await
}
