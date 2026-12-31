//! Compatibility entry points for callers that own the transaction scope.
use crate::store::agent_log_integrity::TransactionLogError;
pub(in crate::store) use cma_core_store::agent_log_segments::writer_gate::{
    read, replace, select_and_fence, slots, GateName, GateRecord, Policy, COLLECTION,
};
use mongodb::Database;

pub(in crate::store) async fn read_scoped(
    database: &Database,
    name: GateName,
    scope: &mut super::transaction_scope::TransactionScope<'_>,
) -> Result<Option<GateRecord>, TransactionLogError> {
    read(database, name, scope.session()).await
}
