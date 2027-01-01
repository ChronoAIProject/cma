use std::collections::BTreeMap;

use cma_sandbox_adapter::provider_reclaimer::{
    finality::{self as provider_finality, PreDispatchObservation, ProviderFinalityError},
    BatchSandboxReclaimer as Reclaimer,
};
use crate::{
    AdapterError, RuntimeAllocationAbsence, RuntimeFinalityReceipt, RuntimeHandle,
    RuntimeProvisionReceipt,
};

pub(crate) use cma_sandbox_adapter::provider_reclaimer::CapturedSandbox;
pub(crate) use provider_finality::DISPATCH_LABEL;
use super::ProviderError;

/// Compatibility boundary for the namespaced provider reclaimer.
#[derive(Clone)]
pub struct BatchSandboxReclaimer(Reclaimer);

impl BatchSandboxReclaimer {
    // formal: blocked — Infer the original provider configuration. | Kubernetes configuration and Adapter reclaimer | Pass the original ProviderError through the boundary. | provider::reclaimer_tests::delete_accepts_only_kubernetes_confirmed_absence
    pub async fn infer() -> Result<Self, ProviderError> {
        Reclaimer::infer().await.map(Self)
    }

    // formal: blocked — Infer the provider configuration for the original namespace. | Kubernetes configuration and Adapter reclaimer | Use the same namespace and reclaimer result. | provider::reclaimer_tests::delete_accepts_only_kubernetes_confirmed_absence
    pub async fn infer_namespaced(namespace: impl Into<String>) -> Result<Self, ProviderError> {
        Reclaimer::infer_namespaced(namespace).await.map(Self)
    }

    // formal: no decision — Wrap the original pair of namespaced clients.
    pub fn namespaced(client: kube::Client, namespace: impl Into<String>) -> Self {
        Self(Reclaimer::namespaced(client, namespace))
    }

    #[must_use]
    // formal: no decision — Forward the original creator restriction.
    pub fn for_creator(self, creator: impl Into<String>) -> Self {
        Self(self.0.for_creator(creator))
    }

    // formal: no decision — Borrow the original namespace.
    pub fn namespace(&self) -> &str {
        self.0.namespace()
    }

    // formal: blocked — Preserve the original read-only cleanup authority check. | Kubernetes list | Forward the scoped one-row read and its exact result. | provider::tests::deferred_cleanup_authority_gates_create_and_discovery_across_clones
    pub async fn preflight_cleanup_authority(&self) -> Result<(), ProviderError> {
        self.0.preflight_cleanup_authority().await
    }

    // formal: blocked — Capture the exact named Sandbox and preserve the original refusal. | Kubernetes GET | Forward the actual handle and checked provider result. | provider::reclaimer_tests::delete_refuses_missing_identity_evidence_on_capture_or_conflict
    pub(crate) async fn capture(
        &self,
        handle: &RuntimeHandle,
    ) -> Result<Option<CapturedSandbox>, ProviderError> {
        self.0.capture(handle).await
    }

    // formal: blocked — Delete using the original captured evidence. | Kubernetes DELETE and GET | Forward the captured UID, resource version and identity unchanged. | provider::reclaimer_tests::delete_refreshes_only_resource_version_after_status_conflict
    pub(crate) async fn delete(&self, captured: CapturedSandbox) -> Result<(), ProviderError> {
        self.0.delete(captured).await
    }

    // formal: blocked — Derive the existing typed provider scope. | Wire scope and Adapter reclaimer | Retain the configured authority and original diagnostic. | provider::reclaimer::finality::tests::allocation_absence_rejects_changed_scope_before_any_absence_read
    pub fn with_finality_authority(self, authority: &str) -> Result<Self, ProviderError> {
        self.0.with_finality_authority(authority).map(Self)
    }

    // formal: blocked — Require the original exact provider scope. | Wire scope and Adapter reclaimer | Preserve missing and invalid scope failures. | provider::reclaimer::finality::tests::allocation_absence_rejects_changed_scope_before_any_absence_read
    pub(crate) fn require_finality_scope(&self) -> crate::Result<()> {
        self.0.require_finality_scope().map_err(Into::into)
    }

    // formal: blocked — Return the pre-dispatch observation for the original operation. | Kubernetes list | Preserve the exact original pre-POST scope and marker checks. | provider::reclaimer::finality::tests::pre_dispatch_list_rejects_existing_marker_or_incomplete_baseline
    pub(crate) async fn observe_before_dispatch(
        &self,
        operation: &str,
    ) -> crate::Result<PreDispatchObservation> {
        self.0.observe_before_dispatch(operation).await.map_err(Into::into)
    }

    // formal: blocked — Forward the original captured binding ingredients. | Kubernetes named GET and Contract receipt | Preserve the operation, digest, expected metadata and predispatch observation. | provider::reclaimer::finality::tests::binding_get_pins_uid_and_rejects_later_replacement_with_copied_labels_without_watch
    pub(crate) async fn capture_for_binding(
        &self,
        handle: &RuntimeHandle,
        operation: &str,
        request_digest: &str,
        response_digest: &str,
        expected_metadata: &BTreeMap<String, String>,
        pre_dispatch: PreDispatchObservation,
    ) -> crate::Result<RuntimeProvisionReceipt> {
        self.0
            .capture_for_binding(
                handle,
                operation,
                request_digest,
                response_digest,
                expected_metadata,
                pre_dispatch,
            )
            .await
            .map_err(Into::into)
    }

    // formal: blocked — Reobserve the original runtime bound by the receipt. | Kubernetes named GET | Forward the receipt unchanged to the incarnation check. | provider::reclaimer::finality::tests::binding_get_pins_uid_and_rejects_later_replacement_with_copied_labels_without_watch
    pub(crate) async fn require_bound_runtime(
        &self,
        original: &RuntimeProvisionReceipt,
    ) -> crate::Result<()> {
        self.0.require_bound_runtime(original).await.map_err(Into::into)
    }

    // formal: blocked — Observe the actual allocation and Pod absence. | Kubernetes lists | Forward the original receipt and preserve exact versions and refusal. | provider::reclaimer::finality::tests::allocation_absence_refuses_original_owner_after_unrelated_pods_and_references
    pub async fn observe_allocation_absence(
        &self,
        original: &RuntimeProvisionReceipt,
    ) -> crate::Result<RuntimeAllocationAbsence> {
        self.0
            .observe_allocation_absence(original)
            .await
            .map_err(Into::into)
    }

    // formal: blocked — Finalize the original bound runtime. | Kubernetes DELETE and lists | Forward the original receipt and operation before the adapter validates acknowledgement and complete absence. | provider::reclaimer::finality::tests::finality_requires_acknowledged_uid_delete_and_complete_absence
    pub(crate) async fn finalize_bound_runtime(
        &self,
        original: &RuntimeProvisionReceipt,
        operation: &str,
    ) -> crate::Result<RuntimeFinalityReceipt> {
        self.0
            .finalize_bound_runtime(original, operation)
            .await
            .map_err(Into::into)
    }
}

// formal: blocked — Resolve the exact operation's dispatch marker. | Sandbox Adapter and Wire digest | Forward the original checked identifier and digest. | provider::reclaimer::finality::tests::pre_dispatch_list_rejects_existing_marker_or_incomplete_baseline
pub(crate) fn dispatch_marker(operation: &str) -> crate::Result<String> {
    provider_finality::dispatch_marker(operation).map_err(Into::into)
}

impl From<ProviderFinalityError> for AdapterError {
    // formal: blocked — Retain the exact typed provider finality failure. | Sandbox Adapter and provider failure conversion | Preserve the refusal category and pass Kubernetes errors through the original HTTP classifier. | provider::reclaimer::finality::tests::allocation_absence_refuses_incomplete_original_and_rebound_name_observations
    fn from(error: ProviderFinalityError) -> Self {
        match error {
            ProviderFinalityError::Rejected(detail) => Self::Rejected(detail),
            ProviderFinalityError::Unavailable(detail) => Self::Unavailable(detail),
            ProviderFinalityError::Unsupported(detail) => Self::Unsupported(detail),
            ProviderFinalityError::Provider(error) => error.into(),
        }
    }
}

#[cfg(test)]
#[path = "."]
mod finality {
    #[path = "runtime_finality_tests.rs"]
    mod tests;
}
