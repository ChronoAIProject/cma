//! CMA adapter for the server-confirmed Agent snapshot.
use super::*;
use cma_core_store::agent_log_segments::snapshot;

pub(super) async fn agent(
    store: &MongoSandboxStore,
    current: &Agent,
    session: &mut ClientSession,
) -> Result<(Document, Timestamp), TransactionLogError> {
    agent_budgeted(store, current, session, None).await
}

pub(super) async fn agent_budgeted(
    store: &MongoSandboxStore,
    current: &Agent,
    session: &mut ClientSession,
    budget: Option<&mut preview_budget::PreviewBudget>,
) -> Result<(Document, Timestamp), TransactionLogError> {
    let namespace = store.agents.namespace();
    let database = store.client.database(&namespace.db);
    snapshot::agent_budgeted::<super::super::source_keys::CmaReadPort>(
        &database,
        &namespace.coll,
        current.id.as_str(),
        session,
        budget,
    )
    .await
}
