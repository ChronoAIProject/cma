pub use crate::hosted_output_json_budget::{Refusal, inspect, validate};

/// Preserve the original Layer 3 rejection variant and bounded diagnostic.
// formal: blocked — Preserve the exact output diagnostic through admitted text. | Sandbox Contract diagnostic text and task-local ingress budget | Apply the checked reason to the actual refusal before the original diagnostic formatting. | hosted::output_json_budget_boundary::runtime_output_json_error_keeps_the_original_rejection_text
pub fn adapter_error(refusal: Refusal) -> cma_sandbox_contract::error::AdapterError {
    cma_sandbox_contract::error::AdapterError::Rejected(
        cma_sandbox_contract::ingress_budget::diagnostic::text(
            crate::hosted_output_json_budget_policy::output_json_refusal_reason(refusal),
        ),
    )
}

#[cfg(test)]
#[test]
fn runtime_output_json_error_keeps_the_original_rejection_text() {
    let message = adapter_error(Refusal::InvalidJson).to_string();
    assert_eq!(
        message,
        cma_sandbox_contract::error::AdapterError::Rejected(
            "runtime output JSON is malformed".into()
        )
        .to_string()
    );
}
