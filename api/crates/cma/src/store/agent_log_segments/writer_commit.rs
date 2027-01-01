//! Bind the shared publication to the application's transactions.
#[cfg(test)]
use super::transaction_scope::TransactionIdentity;
#[cfg(test)]
use crate::store::{
    agent_log_integrity::TransactionLogError,
    agents::agent_replacement_fields,
    sandbox_mongo::{commit_transaction, CommitOutcome, MongoSandboxStore},
};
use cma_core_store::agent_log_segments::writer_commit as shared;
#[cfg(test)]
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
#[cfg(test)]
use mongodb::{bson::Document, ClientSession};

pub(in crate::store) use shared::{
    persist, prepare, publish_captured, publish_existing, publish_prepared, queued,
    AggregateUpdate, PublicationInput, Recorded,
};
#[cfg(test)]
pub(in crate::store) type PreparedPublication = shared::PreparedPublication<TransactionIdentity>;

#[cfg(test)]
#[path = "writer_persist_tests.rs"]
mod tests;
