use std::sync::Arc;

use super::super::store::{DirectRetireWithClaim, RetireOutcomeEncoder, SandboxStoreError};
use super::super::{Sandbox, SandboxStatus};
use super::{require, store_error, SandboxService, SandboxServiceError};
use crate::{now_rfc3339, Caller, Capability, OperationClaim, SandboxId};

impl SandboxService {
    pub async fn delete(
        &self,
        caller: &Caller,
        id: &SandboxId,
    ) -> Result<Sandbox, SandboxServiceError> {
        require(caller, Capability::DeleteOwnSandbox)?;
        let requested_at = now_rfc3339();
        match self
            .store
            .try_retire_owned_sandbox_direct(&caller.subject, id, &requested_at)
            .await
        {
            Ok(Some(retiring)) => return Ok(retiring),
            Ok(None) => {}
            Err(SandboxStoreError::Conflict) => {
                return self.resolve_delete_conflict(caller, id).await;
            }
            Err(SandboxStoreError::LifecycleBusy { .. }) => {
                return Err(SandboxServiceError::RetirementCleanupInProgress);
            }
            Err(SandboxStoreError::InvalidTransaction(
                "sandbox cannot transition to retirement",
            )) => return Err(SandboxServiceError::InvalidState),
            Err(error) => return Err(store_error(error)),
        }
        let sandbox = self.owned(caller, id).await?;
        if matches!(
            sandbox.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        ) {
            return Ok(sandbox);
        }
        if sandbox.revision.checked_add(1).is_none()
            || sandbox.admitted_retained_runtime_transition().is_some()
        {
            return Err(SandboxServiceError::InvalidState);
        }
        match self
            .store
            .retire_owned_sandbox(&sandbox, &requested_at)
            .await
        {
            Ok(retiring) => Ok(retiring),
            Err(SandboxStoreError::Conflict) => self.resolve_delete_conflict(caller, id).await,
            Err(SandboxStoreError::LifecycleBusy { .. }) => {
                Err(SandboxServiceError::RetirementCleanupInProgress)
            }
            Err(error) => Err(store_error(error)),
        }
    }

    pub async fn delete_with_claim(
        &self,
        caller: &Caller,
        id: &SandboxId,
        claim: &OperationClaim,
        encode_outcome: Arc<RetireOutcomeEncoder>,
    ) -> Result<DirectRetireWithClaim, SandboxServiceError> {
        require(caller, Capability::DeleteOwnSandbox)?;
        let requested_at = now_rfc3339();
        self.store
            .try_retire_owned_sandbox_with_claim(
                &caller.subject,
                id,
                &requested_at,
                claim,
                encode_outcome,
            )
            .await
            .map_err(store_error)
    }

    async fn resolve_delete_conflict(
        &self,
        caller: &Caller,
        id: &SandboxId,
    ) -> Result<Sandbox, SandboxServiceError> {
        let current = self.owned(caller, id).await?;
        if matches!(
            current.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        ) {
            Ok(current)
        } else {
            Err(SandboxServiceError::Unavailable(
                "sandbox changed while retirement was requested".into(),
            ))
        }
    }
}
