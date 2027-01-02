use crate::{provider::ProviderSandboxRequest, Result, RuntimeHandle};

/// Provider operations for the admitted retained-home transition.
#[async_trait::async_trait]
pub trait HostedRetainedStartupPolicy: Send + Sync {
    async fn inspect_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
    ) -> Result<crate::RetainedStartupPolicyPredecessor>;

    // formal: no decision — Providers without qualified native Pod identity supply no captured Pod.
    async fn capture_retained_runtime_pod(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
        _boot: &str,
    ) -> Result<Option<crate::RetainedRuntimePod>> {
        Ok(None)
    }

    // formal: no decision — Preserve the refusal when the provider lacks complete inventory.
    async fn verify_retained_predecessor_absent(
        &self,
        _handle: &RuntimeHandle,
        _home: &crate::HomeVolumeAttachment,
        _stopped: &crate::RetainedStartupPolicyPredecessor,
        _captured: &crate::RetainedRuntimePod,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "complete retained predecessor observation".into(),
        ))
    }

    // formal: no decision — Preserve the refusal when the provider lacks replacement evidence.
    async fn observe_retained_replacement(
        &self,
        _handle: &RuntimeHandle,
        _request: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
        _captured: &crate::RetainedRuntimePod,
        _current_boot: &str,
    ) -> Result<crate::RetainedRuntimeReplacement> {
        Err(crate::AdapterError::Unsupported(
            "retained runtime replacement observation".into(),
        ))
    }

    async fn upgrade_retained_policy_with_home(
        &self,
        handle: &RuntimeHandle,
        previous: &ProviderSandboxRequest,
        next: &ProviderSandboxRequest,
        home: &crate::HomeVolumeAttachment,
        admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()>;

    async fn park_retained_policy_with_home(
        &self,
        _handle: &RuntimeHandle,
        _previous: &ProviderSandboxRequest,
        _home: &crate::HomeVolumeAttachment,
        _admission: &crate::RetainedStartupPolicyUpgrade<'_>,
    ) -> Result<()> {
        Err(crate::AdapterError::Unsupported(
            "park retained runtime startup policy".into(),
        ))
    }

    async fn verify_retained_startup_policy(
        &self,
        handle: &RuntimeHandle,
        readback: &crate::RetainedStartupPolicyReadback<'_>,
    ) -> Result<crate::RuntimeStartupPolicyObservation>;
}

pub(super) fn require(
    backend: &dyn super::HostedBackend,
) -> Result<&dyn HostedRetainedStartupPolicy> {
    backend.retained_startup_policy().ok_or_else(|| {
        crate::AdapterError::Unsupported("retained runtime startup policy is unavailable".into())
    })
}
