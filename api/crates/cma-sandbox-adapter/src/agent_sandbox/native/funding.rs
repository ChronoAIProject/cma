//! Layer 3 provider ownership check for funded runtime renewals.

use super::{api_error, rejected, AgentSandboxClient};
use crate::provider_model::ProviderSandboxRequest;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_sandbox_contract::error::Result;
use crate::funding::{self, FundingError};
use serde_json::Value;

// formal: blocked — Return the original qualified deadline text. | Adapter clock and timestamp formatting | Preserve the original request and refusal order. | agent_sandbox::http_tests::funding_http_tests::funding_creation_has_finite_expiry_without_changing_immutable_request_digest
pub(crate) fn deadline(until: u64) -> Result<String> {
    funding::deadline(until)
        .map(|deadline| deadline.as_str().to_owned())
        .map_err(funding_error)
}

// formal: blocked — Apply the existing Sandbox expiry only when a funded window is present. | Adapter clock and Kubernetes JSON projection | Preserve the original request and refusal order. | agent_sandbox::http_tests::funding_http_tests::funding_creation_has_finite_expiry_without_changing_immutable_request_digest
pub(super) fn apply(spec: &mut Value, until: Option<u64>) -> Result<()> {
    funding::apply(spec, until).map_err(funding_error)
}

impl AgentSandboxClient {
    // formal: blocked — Read the exact owned Sandbox before renewing its funded deadline. | Kubernetes named lookup and typed provider errors | Preserve the original request and refusal order. | agent_sandbox::http_tests::funding_http_tests::funding_deadline_is_uid_and_version_fenced_and_retains_home
    pub async fn set_runtime_deadline(
        &self,
        runtime: &RuntimeHandle,
        request: &ProviderSandboxRequest,
        until: u64,
    ) -> Result<()> {
        let deadline = funding::deadline(until).map_err(funding_error)?;
        let actual = self
            .validate_request(runtime, request)
            .await?
            .ok_or_else(|| rejected("funded runtime is absent"))?;
        funding::set_funded_deadline(&self.sandboxes, &actual, &deadline)
            .await
            .map_err(funding_error)
    }
}

// formal: blocked — Preserve the provider error and exact refusal text. | Kubernetes provider error mapping | Preserve the original request and refusal order. | agent_sandbox::http_tests::funding_http_tests::funding_conflict_missing_runtime_and_unconfirmed_patch_fail_closed
fn funding_error(error: FundingError) -> cma_sandbox_contract::error::AdapterError {
    match error {
        FundingError::Rejected(message) => rejected(message),
        FundingError::Provider(error) => api_error(error),
    }
}
