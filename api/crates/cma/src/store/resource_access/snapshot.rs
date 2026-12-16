use layer2_core::resource_access::{ResourceAccessSnapshot, ResourceTarget};
use mongodb::ClientSession;

use super::super::{sandbox_mongo::MongoSandboxStore, sandboxes::read_sandbox};
use super::{snapshot_lineage, snapshot_lineage::SandboxReader, ReadError};

pub(super) async fn read(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    session: &mut ClientSession,
) -> Result<ResourceAccessSnapshot, ReadError> {
    read_in_transaction(store, target, session, read_sandbox).await
}

pub(in crate::store) async fn read_in_transaction(
    store: &MongoSandboxStore,
    target: &ResourceTarget,
    session: &mut ClientSession,
    read_parent: SandboxReader,
) -> Result<ResourceAccessSnapshot, ReadError> {
    Box::pin(snapshot_lineage::read_initial_with_shares(
        store,
        target,
        session,
        false,
        false,
        read_parent,
        None,
    ))
    .await
    .map(|(snapshot, _)| snapshot)
}
