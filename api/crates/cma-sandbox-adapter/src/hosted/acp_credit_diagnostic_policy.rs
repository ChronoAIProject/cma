#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_credit_diagnostic_policy_spec.rs");

/// Select the prompt field for a confirmed credit refusal.
#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    ensures credit_refusal_prompt_rule(capability, prompt, selected),
))]
pub fn credit_refusal_prompt<'a>(
    capability: Option<&str>,
    prompt: Option<&'a str>,
) -> Option<&'a str> {
    let value = capability?;
    if value != "insufficient_credits" {
        return None;
    }
    match prompt {
        Some(identity) => Some(identity),
        None => Some("unavailable"),
    }
}
