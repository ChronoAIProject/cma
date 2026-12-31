use super::acp_credit_diagnostic_policy::credit_refusal_prompt;

/// Record the fixed gateway warning for a confirmed credit refusal.
// formal: core — Select the exact prompt field, then emit the fixed warning. | hosted::acp_credit_diagnostic_policy::credit_refusal_prompt
pub fn trace_credit_refusal(
    capability: Option<&str>,
    prompt_id_hash: Option<&str>,
    agent_correlation_digest: &str,
) {
    let Some(prompt_id_hash) = credit_refusal_prompt(capability, prompt_id_hash) else {
        return;
    };
    // NyxID backend/src/errors/mod.rs maps InsufficientCredits to 402, 11300 and insufficient_credits.
    tracing::warn!(
        target: "cma::model_gateway",
        parent: None,
        event = "model_gateway_credit_refusal",
        source = "managed_model_gateway",
        http_status = 402_u16,
        provider_error_code = 11300_u32,
        failure_class = "insufficient_credits",
        agent_correlation_digest,
        prompt_id_hash = prompt_id_hash,
        "received a model gateway refusal for insufficient credits"
    );
}
