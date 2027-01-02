//! Give the core store's publication readback the log and the rows of this store.

use crate::store::agent_log_telemetry::ScanCaller;
use cma_core_store::agent_worker_transaction::publication_receipt::{
    confirm_publication, PublicationRows,
};
use layer2_core::sandbox::store::SandboxStoreError;

use super::agent_log_segments::source_keys::CmaReadPort;
use super::agent_worker_transaction::PublicationReceipt;
use super::sandbox_mongo::MongoSandboxStore;
use super::sandboxes::read_sandbox;

fn rows(store: &MongoSandboxStore) -> PublicationRows<'_, MongoSandboxStore, CmaReadPort> {
    PublicationRows {
        log: store.logs(),
        core: store.core(),
        read_sandbox,
        caller: ScanCaller::UnknownCommitProof,
    }
}

pub(super) async fn reconcile_publication_after_unknown(
    store: &MongoSandboxStore,
    receipt: &PublicationReceipt,
    snapshot_time: mongodb::bson::Timestamp,
) -> Result<bool, SandboxStoreError> {
    confirm_publication(&rows(store), receipt, snapshot_time).await
}

#[cfg(test)]
pub(super) async fn reconcile_publication(
    store: &MongoSandboxStore,
    receipt: &PublicationReceipt,
) -> Result<bool, SandboxStoreError> {
    let mut session = store
        .client
        .start_session()
        .snapshot(true)
        .await
        .map_err(|error| SandboxStoreError::Unavailable(error.to_string()))?;
    cma_core_store::agent_worker_transaction::publication_receipt::publication_stands(
        &rows(store),
        receipt,
        &mut session,
    )
    .await
}
