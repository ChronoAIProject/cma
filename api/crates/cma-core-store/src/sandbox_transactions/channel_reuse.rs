use super::{ApplyError, SandboxStoreError};
use crate::CoreStore;
use layer2_core::sandbox::{Sandbox, SandboxLifecycleBlocker};

impl CoreStore {
    // formal: open — Refuse quiescence only when the retained allocation still has pending setup. | checks::sandbox_transaction_guards::retained_reuse_blocks_quiescence
    pub async fn require_legacy_reuse_quiescence(
        &self,
        current: &Sandbox,
        next: &Sandbox,
        session: &mut mongodb::ClientSession,
    ) -> Result<(), ApplyError> {
        if self
            .legacy_reuse_blocks_quiescence(current, next, session)
            .await
            .map_err(ApplyError::Driver)?
        {
            return Err(ApplyError::Domain(SandboxStoreError::LifecycleBusy {
                status: current.status,
                reason: SandboxLifecycleBlocker::WorkInProgress,
            }));
        }
        Ok(())
    }
}
