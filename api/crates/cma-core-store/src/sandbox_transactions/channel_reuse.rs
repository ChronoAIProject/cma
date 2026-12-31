use super::{ApplyError, SandboxStoreError};
use crate::CoreStore;
use layer2_core::sandbox::{Sandbox, SandboxLifecycleBlocker};

pub mod rules;

use rules::{require_reuse_quiescence, ReuseQuiescenceError};

impl CoreStore {
    // formal: core — Refuse quiescence with the current status while retained setup is pending. | MongoDB ClientSession | Map the exact original session result and current Sandbox status to the existing apply error. | sandbox_transactions::channel_reuse::rules::require_reuse_quiescence
    pub async fn require_legacy_reuse_quiescence(
        &self,
        current: &Sandbox,
        next: &Sandbox,
        session: &mut mongodb::ClientSession,
    ) -> Result<(), ApplyError> {
        let pending = self
            .legacy_reuse_blocks_quiescence(current, next, session)
            .await;
        require_reuse_quiescence(current.status, pending).map_err(|error| match error {
            ReuseQuiescenceError::Driver(error) => ApplyError::Driver(error),
            ReuseQuiescenceError::PendingSetup { status } => {
                ApplyError::Domain(SandboxStoreError::LifecycleBusy {
                    status,
                    reason: SandboxLifecycleBlocker::WorkInProgress,
                })
            }
        })
    }
}
