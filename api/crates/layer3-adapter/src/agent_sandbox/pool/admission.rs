use std::sync::Arc;

use super::{AgentSandboxPools, NativePoolBinding, Result};

/// Identity shared by pool selection and the eventual durable Claim request.
pub struct NativePoolAllocation<'a> {
    pub sandbox_id: &'a str,
    pub generation: u64,
    pub config_sha256: &'a str,
}

/// The control plane records each dispatch before provider I/O. A cancelled or
/// uncertain dispatch retains its record until its outcome is reconciled.
#[async_trait::async_trait]
pub trait NativePoolAdmissionFence: Send + Sync {
    async fn reserve(&self, allocation: &NativePoolAllocation<'_>) -> Result<String>;
    async fn reserve_target(&self, config_sha256: &str) -> Result<String>;
    async fn selected(&self, permit: &str, binding: &NativePoolBinding) -> Result<()>;
    async fn release(&self, permit: &str) -> Result<()>;
    async fn claimed(
        &self,
        allocation: &NativePoolAllocation<'_>,
        binding: &NativePoolBinding,
        permit: Option<&str>,
    ) -> Result<()>;
    async fn close_for_retirement(&self, binding: &NativePoolBinding) -> Result<bool>;
    async fn retirement_closed(&self, binding: &NativePoolBinding) -> Result<bool>;
}

#[derive(Default)]
pub(super) struct DispatchOutcome {
    pub issued: bool,
    pub uncertain: bool,
}

impl DispatchOutcome {
    pub(super) fn observe_error(&mut self, error: &kube::Error) {
        self.uncertain |= !matches!(error, kube::Error::Api(response) if response.code == 409);
    }
}

impl AgentSandboxPools {
    pub(in crate::agent_sandbox) fn set_admission(
        &mut self,
        admission: Arc<dyn NativePoolAdmissionFence>,
    ) {
        self.admission = Some(admission);
    }

    pub(super) async fn close_admission(&self, binding: &NativePoolBinding) -> Result<bool> {
        match &self.admission {
            Some(admission) => admission.close_for_retirement(binding).await,
            None => Ok(true),
        }
    }

    pub(super) async fn retirement_admitted(&self, binding: &NativePoolBinding) -> Result<bool> {
        match &self.admission {
            Some(admission) => admission.retirement_closed(binding).await,
            None => Ok(true),
        }
    }

    pub(super) async fn settle_selection(
        &self,
        permit: Option<String>,
        result: Result<NativePoolBinding>,
        outcome: &DispatchOutcome,
    ) -> Result<NativePoolBinding> {
        if let Some((admission, permit)) = self.admission.as_ref().zip(permit.as_deref()) {
            match &result {
                Ok(binding) if !outcome.uncertain => admission.selected(permit, binding).await?,
                Err(_) if !outcome.issued => admission.release(permit).await?,
                _ => (),
            }
        }
        result
    }

    pub(super) async fn reserve_allocation(
        &self,
        allocation: &NativePoolAllocation<'_>,
    ) -> Result<Option<String>> {
        match &self.admission {
            Some(admission) => admission.reserve(allocation).await.map(Some),
            None => Ok(None),
        }
    }

    pub(super) async fn reserve_target(&self, config_sha256: &str) -> Result<Option<String>> {
        match &self.admission {
            Some(admission) => admission.reserve_target(config_sha256).await.map(Some),
            None => Ok(None),
        }
    }

    pub(super) async fn settle_target<T>(
        &self,
        permit: Option<String>,
        outcome: &DispatchOutcome,
        result: Result<T>,
    ) -> Result<T> {
        if let Some((admission, permit)) = self.admission.as_ref().zip(permit.as_deref()) {
            if !outcome.issued || (result.is_ok() && !outcome.uncertain) {
                admission.release(permit).await?;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests;
