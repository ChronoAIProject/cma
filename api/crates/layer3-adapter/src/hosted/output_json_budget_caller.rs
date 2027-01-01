pub(super) use cma_sandbox_adapter::hosted_output_json_budget::{inspect, validate, Refusal};

/// Preserve the original Layer 3 rejection variant and bounded diagnostic.
pub(super) fn adapter_error(refusal: Refusal) -> crate::AdapterError {
    crate::AdapterError::Rejected(crate::ingress_budget::diagnostic::text(
        cma_sandbox_adapter::hosted_output_json_budget_policy::output_json_refusal_reason(refusal),
    ))
}

#[cfg(test)]
#[test]
fn runtime_output_json_error_keeps_the_original_rejection_text() {
    let message = adapter_error(Refusal::InvalidJson).to_string();
    assert_eq!(message, crate::AdapterError::Rejected("runtime output JSON is malformed".into()).to_string());
}
