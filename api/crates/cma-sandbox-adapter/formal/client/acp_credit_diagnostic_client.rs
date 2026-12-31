use cma_sandbox_adapter::acp_credit_diagnostic_policy::credit_refusal_prompt;
use vstd::prelude::*;

verus! {

pub fn check_credit_refusal_prompt(capability: Option<&str>, prompt: Option<&str>) {
    let selected = credit_refusal_prompt(capability, prompt);
    assert((selected is Some) == (capability is Some && capability->0@ == "insufficient_credits"@));
    assert(selected is Some && prompt is Some ==> selected->0@ == prompt->0@);
    assert(selected is Some && prompt is None ==> selected->0@ == "unavailable"@);
}

pub fn exact_credit_refusal_prompt_examples() {
    let correlated = credit_refusal_prompt(Some("insufficient_credits"), Some("prompt-original"));
    let uncorrelated = credit_refusal_prompt(Some("insufficient_credits"), None);
    let other = credit_refusal_prompt(Some("provider_turn_failed"), Some("prompt-original"));
    let absent = credit_refusal_prompt(None, Some("prompt-original"));
    proof {
        reveal_strlit("insufficient_credits");
        reveal_strlit("provider_turn_failed");
        reveal_strlit("prompt-original");
    }
    assert(correlated is Some && correlated->0@ == "prompt-original"@); // checks credit_refusal_prompt_rule with acp_credit_diagnostic_client::exact_credit_refusal_prompt_examples in acp_credit_diagnostic::credit_refusal_preserves_the_original_prompt
    assert(uncorrelated is Some && uncorrelated->0@ == "unavailable"@);
    assert(other is None && absent is None);
}

}
