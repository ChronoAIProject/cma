use crate::{ConversationUpdate, PromptIdentity};

pub(super) fn trace_credit_refusal(update: &ConversationUpdate, agent_correlation_digest: &str) {
    let (capability, prompt_id) = match update {
        ConversationUpdate::FailedForPrompt {
            capability,
            prompt_id,
            ..
        } => (capability, Some(prompt_id)),
        ConversationUpdate::Failed { capability, .. } => (capability, None),
        _ => return,
    };
    if capability.as_deref() != Some("insufficient_credits") {
        return;
    }
    tracing::warn!(
        target: "cma::model_gateway",
        parent: None,
        event = "model_gateway_credit_refusal",
        source = "managed_model_gateway",
        http_status = 402_u16,
        provider_error_code = 11300_u32,
        failure_class = "insufficient_credits",
        agent_correlation_digest,
        prompt_id_hash = prompt_id.map(PromptIdentity::as_str).unwrap_or("unavailable"),
        "received a model gateway refusal for insufficient credits"
    );
}

#[cfg(test)]
#[path = "acp_credit_diagnostic_tests.rs"]
mod tests;
