//! Convert the available provider errors through their canonical Contract type.

use cma_runtime_wire::runtime_failure::NativeClaimGuardReason;
use cma_sandbox_contract::error::AdapterError;

use crate::{
    assignment::AssignmentError,
    claim_readiness::ClaimReadinessError,
    hosted_adapter::Refusal,
    hosted_deployment::DeploymentError,
    lifecycle::LifecycleError,
    native_claims::NativeClaimError,
    nonexecuting::InspectionError,
    pool_model_verify::PoolVerificationError,
    provider_model::ProviderError,
    provider_model_policy::{provider_http_rejection, ProviderHttpRejection},
    provider_reclaimer::finality::ProviderFinalityError,
    retirement::RetirementError,
    runtime_recovery::RecoveryError,
};

// formal: no decision — Wrap the supplied diagnostic in the original category.
fn rejected(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}

// formal: no decision — Wrap the supplied diagnostic in the original category.
fn unavailable(detail: &str) -> AdapterError {
    AdapterError::Unavailable(detail.into())
}

// formal: blocked — Keep the native provider error and its receiver dependency publication. | Kubernetes client and scoped observation | Record the original cause before selecting the same HTTP refusal detail. | agent_sandbox::tests::kubernetes_resource_version_conflict_is_retryable_but_other_refusals_are_not
pub fn api_error(error: kube::Error) -> AdapterError {
    observe_receiver_dependency(&error);
    match error {
        kube::Error::Api(response) if response.code == 409 && response.reason == "Conflict" => {
            // Let the durable worker re-read and verify the same UID-bound resources.
            unavailable("Kubernetes Sandbox resource changed; retry after revalidation")
        }
        kube::Error::Api(response) if response.code == 429 => {
            AdapterError::AtCapacity("Kubernetes API throttled the request".into())
        }
        kube::Error::Api(response) if matches!(response.code, 400 | 401 | 403 | 409 | 422) => {
            rejected(&format!(
                "Kubernetes rejected Sandbox operation ({})",
                response.code
            ))
        }
        _ => unavailable("Kubernetes Sandbox operation failed"),
    }
}

// formal: no decision — Record the existing Kubernetes receiver classification in the active scoped observation.
pub fn observe_receiver_dependency(error: &kube::Error) {
    crate::native_http_observation::NativeHttpObservation::record_origin(
        crate::native_http_observation::kube_failure(error),
    );
}

// formal: blocked — Preserve the exact provider verification refusal. | Adapter verification error and allocation | Return the original identity, drift and conflict categories. | agent_sandbox::pool::tests::native_claim_errors_keep_the_existing_adapter_routes
pub fn pool_verification_error(error: PoolVerificationError) -> AdapterError {
    match error {
        PoolVerificationError::Identity => rejected("native pool resource identity does not match"),
        PoolVerificationError::ConfigurationDrift => {
            AdapterError::NativePoolConfigurationDrift
        }
        PoolVerificationError::Conflict => {
            rejected("native pool resource conflicts with its recorded configuration")
        }
    }
}

impl From<ProviderError> for AdapterError {
    // formal: blocked — Convert provider response errors to the original Layer 3 error and diagnostic. | Provider reply and std::fmt | Observe HTTP rejection status through provider_http_rejection and preserve the original detail and category. | provider::tests::provider_error_preserves_wire_status_category_and_detail
    fn from(error: ProviderError) -> Self {
        match error {
            ProviderError::Unreachable(detail) => AdapterError::Unavailable(detail),
            ProviderError::Incomplete { pages, page_size } => AdapterError::Unavailable(
                format!("sandbox listing did not end after {pages} pages of {page_size}"),
            ),
            ProviderError::Rejected { status, detail } => match provider_http_rejection(status) {
                ProviderHttpRejection::AtCapacity => AdapterError::AtCapacity(detail),
                ProviderHttpRejection::Unavailable => AdapterError::Unavailable(detail),
                ProviderHttpRejection::Rejected => {
                    AdapterError::Rejected(format!("{status}: {detail}"))
                }
            },
            ProviderError::Malformed(detail) | ProviderError::IdentityMismatch(detail) => {
                AdapterError::Rejected(detail)
            }
            ProviderError::Unsupported(detail) => AdapterError::Unsupported(detail),
        }
    }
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

impl From<NativeClaimError> for AdapterError {
    // formal: blocked — Preserve the four Claim provider and refusal routes. | Foreign Kubernetes and Adapter errors | Convert provider and shape errors with their existing mappers, and preserve rejected and unavailable details. | agent_sandbox::pool::tests::native_claim_errors_keep_the_existing_adapter_routes
    fn from(error: NativeClaimError) -> Self {
        match error {
            NativeClaimError::Provider(error) => api_error(error),
            NativeClaimError::Shape(error) => pool_verification_error(error),
            NativeClaimError::Rejected(detail) => rejected(detail),
            NativeClaimError::Unavailable(detail) => unavailable(detail),
        }
    }
}

impl From<Refusal> for AdapterError {
    // formal: no decision — Project each named refusal to its corresponding public variant without changing the diagnostic.
    fn from(value: Refusal) -> Self {
        match value {
            Refusal::Rejected(text) => Self::Rejected(text.into()),
            Refusal::Unsupported(text) => Self::Unsupported(text.into()),
            Refusal::Unavailable(text) => Self::Unavailable(text.into()),
        }
    }
}

impl From<DeploymentError> for AdapterError {
    // formal: no decision — Keep the original named source payload and its established conversion.
    fn from(error: DeploymentError) -> Self {
        match error {
            DeploymentError::Rejected(detail) => Self::Rejected(detail),
            DeploymentError::Provider(error) => error.into(),
            DeploymentError::Wire(error) => error.into(),
        }
    }
}

impl From<RetirementError> for AdapterError {
    // formal: blocked — Forward the original typed provider retirement error. | Kubernetes provider observation and Layer 3 refusal type | Preserve provider telemetry and the original messages. | adapter_error::retirement_retains_the_original_provider_and_local_refusals
    fn from(error: RetirementError) -> Self {
        match error {
            RetirementError::Provider(error) => api_error(error),
            RetirementError::Rejected(message) => rejected(message),
            RetirementError::Unavailable(message) => unavailable(message),
        }
    }
}

impl From<LifecycleError> for AdapterError {
    // formal: blocked — Translate the original provider lifecycle error. | Kubernetes observer and Runtime Wire error | Preserve exact provider telemetry and typed refusal. | agent_sandbox::pool::native_home_tests::runtime_render_read_tests::native_runtime_render_preserves_claim_then_volume_then_member_error_order
    fn from(error: LifecycleError) -> Self {
        match error {
            LifecycleError::Provider(error) => api_error(error),
            LifecycleError::Rejected(detail) => rejected(detail),
            LifecycleError::Unavailable(detail) => unavailable(detail),
            LifecycleError::Wire(error) => error.into(),
        }
    }
}

impl From<RecoveryError> for AdapterError {
    // formal: blocked — Keep the original recovery error category and public diagnostic. | Kube and foreign error mapping | Delegate provider errors to the original mapper and preserve fixed local messages. | agent_sandbox::runtime_recovery::tests::recovery_command_rejects_exit_output_and_identity_failures_without_private_diagnostics
    fn from(error: RecoveryError) -> Self {
        match error {
            RecoveryError::Provider(error) => api_error(error),
            RecoveryError::Rejected(detail) => rejected(detail),
            RecoveryError::Unavailable(detail) => unavailable(detail),
        }
    }
}

impl From<AssignmentError> for AdapterError {
    // formal: blocked — Preserve source errors across the Adapter port. | Kubernetes observation and Runtime Wire error types | Keep the original provider telemetry and typed refusal. | adapter_error::assignment_retains_the_original_wire_provider_and_local_refusals
    fn from(error: AssignmentError) -> Self {
        match error {
            AssignmentError::Provider(error) => api_error(error),
            AssignmentError::Rejected(detail) => Self::Rejected(detail),
            AssignmentError::Unavailable(detail) => unavailable(detail),
            AssignmentError::Wire(error) => error.into(),
        }
    }
}

impl From<InspectionError> for AdapterError {
    // formal: blocked — Preserve Layer 3 Kubernetes error telemetry and exact failure classification. | Typed provider error | Map each Adapter variant to its existing Layer 3 result. | agent_sandbox::nonexecuting::tests::inspection_error_keeps_layer3_refusals
    fn from(error: InspectionError) -> Self {
        match error {
            InspectionError::Provider(error) => api_error(error),
            InspectionError::Rejected(detail) => rejected(detail),
            InspectionError::Unavailable(detail) => unavailable(detail),
        }
    }
}

impl ClaimReadinessError for AdapterError {
    // formal: no decision — Wrap the original readiness reason in the port error.
    fn refused(reason: NativeClaimGuardReason) -> Self {
        AdapterError::NativeClaimNotReady(reason)
    }

    // formal: blocked — Extract only an existing typed readiness refusal. | Layer 3 AdapterError variants | Preserve each original reason. No other provider error has a readiness reason. | claim_readiness_keeps_original_error_categories
    fn reason(&self) -> Option<NativeClaimGuardReason> {
        match self {
            AdapterError::NativeClaimNotReady(reason) => Some(*reason),
            _ => None,
        }
    }

    // formal: no decision — Carry the exact rejection message into the existing error.
    fn rejected(message: &'static str) -> Self {
        rejected(message)
    }

    // formal: blocked — Classify the existing provider unavailable outcome. | Layer 3 AdapterError variants | Preserve the original match used by the initial poll and bounded recheck. | claim_readiness_keeps_original_error_categories
    fn unavailable(&self) -> bool {
        matches!(self, AdapterError::Unavailable(_))
    }

    // formal: blocked — Classify the existing provider capacity refusal. | Layer 3 AdapterError variants | Preserve the original recheck-only capacity handling. | claim_readiness_keeps_original_error_categories
    fn at_capacity(&self) -> bool {
        matches!(self, AdapterError::AtCapacity(_))
    }
}
