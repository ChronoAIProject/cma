use cma_sandbox_adapter::acp_provider_failure;

use super::acp::Outcome;

// formal: blocked — Carry the Adapter's fixed diagnostic into the original Outcome. | Layer 3 Outcome and cross-crate diagnostic renderer | Pass the actual message and flags to the checked provider failure plan. | recognized_provider_failures_use_only_the_bounded_transport_status
pub(super) fn normalize(message: &str, bounded_json: bool, explicit_error: bool) -> Outcome {
    failed(acp_provider_failure::normalize(
        message,
        bounded_json,
        explicit_error,
    ))
}

// formal: blocked — Carry the original generic fallback into the existing Outcome. | Layer 3 Outcome and cross-crate diagnostic renderer | Preserve the exact text selected by provider_failure_text. | missing_or_empty_diagnostics_remain_generic
pub(super) fn unknown() -> Outcome {
    failed(acp_provider_failure::unknown())
}

// formal: no decision — Transfer the two owned strings into the original Failed outcome.
fn failed((capability, message): (String, String)) -> Outcome {
    Outcome::Failed {
        capability: Some(capability),
        message,
    }
}

#[cfg(test)]
pub(super) fn classify_credit(message: &str, bounded_json: bool) -> Option<Outcome> {
    cma_sandbox_adapter::acp_credit_failure::classify(message, bounded_json)
        .map(|(class, message)| failed((class.into(), message.into())))
}

#[cfg(test)]
#[path = "acp_provider_failure_tests.rs"]
mod tests;
