//! Use the existing Sandbox collection and quarantine hooks for retirement discovery.
use super::*;
use cma_core_store::sealed_retirement_discovery;

pub(in crate::store) use sealed_retirement_discovery::{RetirementPage, SealedRetirement};

impl MongoSandboxStore {
    pub(crate) async fn due_sealed_retirements(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
    ) -> Result<RetirementPage, SandboxStoreError> {
        sealed_retirement_discovery::due_sealed_retirements(
            &self.sandboxes,
            scope,
            after,
            limit,
            crate::store::sandbox_quarantine::exclude,
            crate::store::schema::log_held_document,
        )
        .await
    }

    pub(in crate::store) async fn retirement_page(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<SandboxId>>,
        limit: u16,
        filter: Document,
    ) -> Result<RetirementPage, SandboxStoreError> {
        sealed_retirement_discovery::retirement_page(
            &self.sandboxes,
            scope,
            after,
            limit,
            filter,
            crate::store::sandbox_quarantine::exclude,
            crate::store::schema::log_held_document,
        )
        .await
    }
}
