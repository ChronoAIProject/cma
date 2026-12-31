use super::acp_provider_failure_policy::{
    provider_failure_plan, provider_failure_text, ProviderFailurePlan, ProviderFailureText,
};

const CONTINUATION: &str = "The failed turn will not be replayed automatically. Earlier work may have completed; review the conversation before sending a new message to continue.";

// formal: blocked — Decode the original credit envelope and render the selected safe text. | Serde JSON and String formatting | Use provider_failure_plan on the original message and credit result, then render provider_failure_text. | original_credit_and_fixed_provider_diagnostics
pub fn normalize(message: &str, bounded_json: bool, explicit_error: bool) -> (String, String) {
    let credit = crate::acp_credit_failure::classify(message, bounded_json);
    let plan = provider_failure_plan(credit, message, explicit_error);
    render(provider_failure_text(plan))
}

// formal: core — Render the fixed generic failure and continuation. | hosted::acp_provider_failure_policy::provider_failure_text
pub fn unknown() -> (String, String) {
    render(provider_failure_text(ProviderFailurePlan::Unknown))
}

// formal: blocked — Materialize the selected capability and message in their original allocation order. | String allocation and formatting | Append the literal continuation only when provider_failure_text requests it. | original_credit_and_fixed_provider_diagnostics
fn render(text: ProviderFailureText) -> (String, String) {
    let capability = text.capability.to_owned();
    let message = if text.append_continuation {
        format!("{} {CONTINUATION}", text.summary)
    } else {
        text.summary.to_owned()
    };
    (capability, message)
}
