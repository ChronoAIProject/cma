use std::sync::Arc;

use super::dispatch_audit::{DispatchAudit, NativePoolAuditMode, NativePoolAuditRequest};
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
    fn dispatch_audit_mode(&self) -> Option<NativePoolAuditMode> {
        None
    }
    async fn append_dispatch_audit(
        &self,
        _permit: &str,
        _writer: &str,
        _request: &NativePoolAuditRequest,
    ) -> Result<()> {
        Err(super::rejected("native pool dispatch audit is unavailable"))
    }
    async fn finish_dispatch_send(
        &self,
        _permit: &str,
        _writer: &str,
        _audit_id: &str,
        _sequence: i64,
    ) -> Result<()> {
        Err(super::rejected("native pool dispatch audit is unavailable"))
    }
    async fn seal_dispatch_audit(
        &self,
        _permit: &str,
        _writer: &str,
        _sequence: i64,
    ) -> Result<()> {
        Err(super::rejected("native pool dispatch audit is unavailable"))
    }
    async fn reserve(&self, allocation: &NativePoolAllocation<'_>) -> Result<String>;
    /// Bind the permit's durable dispatch identity to this logical allocation.
    async fn reserve_named(&self, _: &NativePoolAllocation<'_>, _: &str) -> Result<String> {
        Err(super::rejected(
            "named native pool admission is unavailable",
        ))
    }
    async fn reserve_target(&self, config_sha256: &str) -> Result<String>;
    async fn selected(&self, permit: &str, binding: &NativePoolBinding) -> Result<()>;
    async fn release(&self, permit: &str) -> Result<()>;
    async fn claimed(
        &self,
        allocation: &NativePoolAllocation<'_>,
        binding: &NativePoolBinding,
        permit: Option<&str>,
    ) -> Result<()>;
    async fn claimed_named(
        &self,
        _: &NativePoolAllocation<'_>,
        _: &str,
        _: &NativePoolBinding,
        _: Option<&str>,
    ) -> Result<()> {
        Err(super::rejected(
            "named native pool admission is unavailable",
        ))
    }
    async fn close_for_retirement(&self, binding: &NativePoolBinding) -> Result<bool>;
    async fn retirement_closed(&self, binding: &NativePoolBinding) -> Result<bool>;
}

#[derive(Default)]
pub(super) struct DispatchOutcome {
    pub(super) audit: Option<DispatchAudit>,
    acknowledged: bool,
    pub uncertain: bool,
}

impl DispatchOutcome {
    pub(super) fn observe_write<T>(&mut self, result: &std::result::Result<T, kube::Error>) {
        match result {
            Ok(_) => self.acknowledged = true,
            Err(kube::Error::Api(response)) if response.code == 409 => (),
            Err(_) => self.uncertain = true,
        }
    }

    fn can_release(&self, completed: bool) -> bool {
        !self.uncertain && (completed || !self.acknowledged)
    }
}

impl AgentSandboxPools {
    pub(super) fn dispatch_outcome(&self, permit: Option<&str>) -> DispatchOutcome {
        let audit = self
            .admission
            .as_ref()
            .zip(permit)
            .and_then(|(admission, permit)| {
                admission
                    .dispatch_audit_mode()
                    .map(|mode| DispatchAudit::new(admission.clone(), permit, mode))
            });
        DispatchOutcome {
            audit,
            ..DispatchOutcome::default()
        }
    }

    pub(in crate::agent_sandbox) fn set_admission(
        &mut self,
        admission: Arc<dyn NativePoolAdmissionFence>,
    ) {
        self.admission = Some(admission);
    }

    pub(super) async fn close_admission(&self, binding: &NativePoolBinding) -> Result<bool> {
        match &self.admission {
            Some(admission) => admission.close_for_retirement(binding).await,
            None => Ok(false),
        }
    }

    pub(super) async fn retirement_admitted(&self, binding: &NativePoolBinding) -> Result<bool> {
        match &self.admission {
            Some(admission) => admission.retirement_closed(binding).await,
            None => Ok(false),
        }
    }

    pub(super) async fn settle_selection(
        &self,
        permit: Option<String>,
        result: Result<NativePoolBinding>,
        outcome: &DispatchOutcome,
    ) -> Result<NativePoolBinding> {
        outcome.seal_audit().await?;
        if let Some((admission, permit)) = self.admission.as_ref().zip(permit.as_deref()) {
            match &result {
                Ok(binding) if !outcome.uncertain => admission.selected(permit, binding).await?,
                Err(_) if outcome.can_release(false) => admission.release(permit).await?,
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
        outcome.seal_audit().await?;
        if let Some((admission, permit)) = self.admission.as_ref().zip(permit.as_deref()) {
            if outcome.can_release(result.is_ok()) {
                admission.release(permit).await?;
            }
        }
        result
    }
}

#[cfg(test)]
pub(super) mod tests;
