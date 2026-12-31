//! Atomically publish the restart and any terminal event from the original Stop.

use super::ApplyError;
use crate::store::{
    agent_conversation_store::ApplyError as BudgetError,
    agent_log_integrity::TransactionLogError,
    agent_log_segments::{
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
    },
    budget::settle_owner_stop,
    sandbox_mongo::MongoSandboxStore,
};
use cma_core_store::agent_control_transaction::publication;
pub(in crate::store) use cma_core_store::agent_restart_receipt::RecordedRestart;
pub(in crate::store) use cma_core_store::control_publication_error::PublicationError;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::Agent;
use mongodb::{bson::Document, ClientSession};

pub(in crate::store) fn settle_stop_budget<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    at: &'a str,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>> {
    Box::pin(async move {
        settle_owner_stop(store, current, at, session)
            .await
            .map_err(|error| match error {
                BudgetError::Driver(error) => TransactionLogError::Driver(error),
                BudgetError::Domain(error) => TransactionLogError::Domain(error),
            })
    })
}

pub(in crate::store) async fn record<'session>(
    store: &MongoSandboxStore,
    scope: TransactionScope<'session>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<(Option<RecordedRestart>, &'session mut ClientSession), ApplyError> {
    let source = (store.logs(), store.core());
    publication::record(source, settle_stop_budget, scope, row, input, update).await
}

pub(in crate::store) async fn record_in_scope(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<Option<RecordedRestart>, PublicationError> {
    let source = (store.logs(), store.core());
    publication::record_in_scope(source, settle_stop_budget, scope, row, input, update).await
}
