//! Compatibility entry points for callers that own the transaction scope.
use crate::store::agent_log_integrity::TransactionLogError;
pub(in crate::store) use cma_core_store::agent_log_segments::writer_gate::{
    read, select_and_fence, selects_pending_worker, slots, GateName, GateRecord, COLLECTION,
};
#[cfg(test)]
pub(in crate::store) use cma_core_store::agent_log_segments::writer_gate::{replace, Policy};
use layer2_core::sandbox::Agent;
use mongodb::Database;

pub(in crate::store) async fn read_scoped(
    database: &Database,
    name: GateName,
    scope: &mut super::transaction_scope::TransactionScope<'_>,
) -> Result<Option<GateRecord>, TransactionLogError> {
    read(database, name, scope.session()).await
}

pub(in crate::store) async fn selects_pending_worker_scoped(
    database: &Database,
    agent: &Agent,
    scope: &mut super::transaction_scope::TransactionScope<'_>,
) -> Result<bool, TransactionLogError> {
    selects_pending_worker(database, agent, scope.session()).await
}
