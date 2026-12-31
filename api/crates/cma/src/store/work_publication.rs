//! Scope ordinary worker writes to the store whose claims they fence.

use cma_core_store::transaction_terminal::publication::{publication_scope, PublicationFence};
use cma_core_store::work_publication as publication;
pub(super) use cma_core_store::work_publication::{
    for_collection, parent, retry_workspace_write, sandbox, workspace, workspace_deadline,
    FenceError,
};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Workspace;
use mongodb::bson::Document;

use super::sandbox_mongo::MongoSandboxStore;

pub(super) mod workspace;

/// Each worker transaction writes its original authority row. This includes
/// transactions that publish only to a parent/child or an event collection.
/// A competing renewal/takeover then conflicts with the same transaction;
/// revision CAS on a different aggregate is never substituted for work custody.
/// Typed transaction callers retain the original driver error and all labels.
pub(super) async fn fence_transaction(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
) -> Result<(), FenceError> {
    publication::fence_transaction(
        store.core(),
        session,
        MongoSandboxStore::create_owns_workspace,
        super::sandboxes::read_sandbox,
    )
    .await
}

impl MongoSandboxStore {
    pub(crate) fn with_workspace_renewal_fence_reuse(mut self, enabled: bool) -> Self {
        self.workspace_renewal_fence_reuse = enabled;
        self
    }
}

/// The transaction opener applies the scoped fence on every attempt. Renewal
/// can reuse its parent write when the scope covers the exact Workspace.
pub(super) fn renewal_parent_is_covered(
    store: &MongoSandboxStore,
    claimed: &Workspace,
) -> Result<bool, SandboxStoreError> {
    if !store.workspace_renewal_fence_reuse
        || !STORE
            .try_with(|scoped| {
                std::sync::Arc::ptr_eq(&store.agent_writes, &scoped.agent_writes)
                    && store.workspaces.namespace() == scoped.workspaces.namespace()
            })
            .unwrap_or(false)
    {
        return Ok(false);
    }
    publication::renewal_parent_is_covered(claimed)
}

tokio::task_local! { static STORE: MongoSandboxStore; }

pub(super) async fn scope<T>(
    store: &MongoSandboxStore,
    work: impl std::future::Future<Output = T>,
) -> T {
    let fence = std::sync::Arc::new(store.clone());
    STORE
        .scope(store.clone(), publication_scope(fence, work))
        .await
}

pub(super) async fn scope_if_active<T>(
    store: &MongoSandboxStore,
    work: impl std::future::Future<Output = T>,
) -> T {
    if is_scoped() {
        scope(store, work).await
    } else {
        work.await
    }
}

pub(super) fn is_scoped() -> bool {
    STORE.try_with(|_| ()).is_ok()
}

/// When the active `work_publication` scope covers exactly `sandbox_id`, return
/// the identical `sandboxes` predicate that `fence_transaction` enforces so a
/// single-`bulk_write` transaction can fold `$inc: { work_publication_fence: 1 }`
/// into its `sandboxes` write without paying two extra RTTs.
pub(super) fn folded_sandbox_fence(sandbox_id: &str) -> Option<Document> {
    if !is_scoped() {
        return None;
    }
    publication::folded_sandbox_fence(sandbox_id)
}

/// The shared transaction entry point covers dependent Agent, event, metering
/// and parent writers invoked by a worker, including nested service calls.
impl PublicationFence for MongoSandboxStore {
    fn fence<'a>(
        &'a self,
        session: &'a mut mongodb::ClientSession,
    ) -> futures_util::future::BoxFuture<'a, Result<(), mongodb::error::Error>> {
        Box::pin(async move {
            fence_transaction(self, session)
                .await
                .map_err(into_driver)
        })
    }
}

/// Keep a driver error with its labels and carry a refusal of the store inside one.
fn into_driver(error: FenceError) -> mongodb::error::Error {
    match error {
        FenceError::Domain(error) => mongodb::error::Error::custom(error),
        FenceError::Driver(error) => error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fence_failure_keeps_its_driver_error_or_carries_the_refusal() {
        let refusal = into_driver(FenceError::Domain(SandboxStoreError::Conflict));
        assert_eq!(
            refusal.get_custom::<SandboxStoreError>(),
            Some(&SandboxStoreError::Conflict)
        );
        let driver = into_driver(FenceError::Driver(mongodb::error::Error::custom("detail")));
        assert_eq!(driver.get_custom::<&str>(), Some(&"detail"));
    }
}
