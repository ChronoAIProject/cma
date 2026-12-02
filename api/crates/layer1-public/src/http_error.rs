//! Bounded error classification attached by public HTTP response mappers.

/// The error code approved for an HTTP metrics label.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HttpErrorCode(&'static str);

impl HttpErrorCode {
    pub(crate) fn classify(code: &str) -> Option<Self> {
        // Public error codes are strings. Only these reviewed spellings may
        // become labels, even if a mapper is later given an upstream code.
        // Keep this list sorted for binary search.
        const CODES: &[&str] = &[
            "admission_ceilings_writes_unavailable",
            "admission_control_writes_unavailable",
            "admission_paused",
            "agent_command_admission_aborted",
            "agent_command_admission_conflict",
            "agent_command_key_conflict",
            "agent_command_not_admissible",
            "agent_command_queue_full",
            "agent_history_unavailable",
            "agent_not_found",
            "agent_owner_unavailable",
            "agent_read_unavailable",
            "authentication_required",
            "budget_unavailable",
            "buffered_read_capacity_exhausted",
            "command_authority_required",
            "forbidden",
            "instance_service_unavailable",
            "invalid_idempotency_key",
            "invalid_json",
            "invalid_pressure_policy",
            "invalid_request",
            "invalid_response_input",
            "invalid_state",
            "json_content_type_required",
            "method_not_allowed",
            "model_budget_writes_unavailable",
            "model_funding_binding_changed",
            "model_funding_checkpoint_conflict",
            "model_funding_expired",
            "model_funding_insufficient",
            "model_funding_reconciliation_required",
            "model_funding_unavailable",
            "model_funding_unsupported",
            "model_mismatch",
            "not_authenticated",
            "not_found",
            "organization_authority_unavailable",
            "owner_budget_exhausted",
            "partition_agent_missing",
            "partition_agent_unavailable",
            "platform_budget_exhausted",
            "provider_unavailable",
            "public_stream_capacity_exhausted",
            "rate_limited",
            "relay_capacity_exhausted",
            "relay_observer_capacity_exhausted",
            "request_budget_unavailable",
            "request_too_large",
            "resource_access_unavailable",
            "response_forbidden",
            "response_not_found",
            "response_unavailable",
            "runtime_refused",
            "runtime_request_capacity_exhausted",
            "runtime_stream_capacity_exhausted",
            "runtime_unavailable",
            "sandbox_backend_unavailable",
            "sandbox_capacity_unavailable",
            "sandbox_credential_setup_required",
            "sandbox_not_found",
            "service_catalogue_unavailable",
            "service_not_granted",
            "session_capacity_unavailable",
            "session_renewal_required",
            "skill_catalogue_unavailable",
            "turn_budget_exhausted",
        ];
        CODES
            .binary_search(&code)
            .ok()
            .map(|index| Self(CODES[index]))
    }

    pub fn label(self) -> &'static str {
        self.0
    }
}
