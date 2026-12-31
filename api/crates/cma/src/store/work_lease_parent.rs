//! Pass current application authority into Workspace renewal parent fencing.

use layer2_core::sandbox::Workspace;

use super::sandbox_mongo::MongoSandboxStore;
use super::sandboxes::read_sandbox;
use super::work_publication::{self, FenceError};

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
        |filter, id| {
            let filter = work_publication::sandbox(filter, id)?;
            let filter = work_publication::parent(filter, id)?;
            Ok(super::work_schema::query(filter))
        },
    )
    .await
}
