//! Pass current application authority into Workspace renewal parent fencing.

use cma_core_store::work_publication::constrain_parent;
use layer2_core::sandbox::Workspace;

use super::sandbox_mongo::MongoSandboxStore;
use super::sandboxes::read_sandbox;
use super::work_publication::FenceError;

pub(super) async fn fence_parent_transaction(
    store: &MongoSandboxStore,
    claimed: &Workspace,
    session: &mut mongodb::ClientSession,
) -> Result<bool, FenceError> {
    cma_core_store::work_lease_parent::fence_parent_transaction(
        &store.sandboxes,
        claimed,
        session,
        MongoSandboxStore::create_owns_workspace,
        read_sandbox,
        constrain_parent,
    )
    .await
}
