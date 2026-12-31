use cma_sandbox_adapter::acp_credit_diagnostic_policy::credit_refusal_prompt;

#[test]
fn credit_refusal_preserves_the_original_prompt() {
    let capability = Some("insufficient_credits");
    assert_eq!(
        credit_refusal_prompt(capability, Some("prompt-original")),
        Some("prompt-original")
    );
    assert_eq!(credit_refusal_prompt(capability, None), Some("unavailable"));
    assert_eq!(credit_refusal_prompt(capability, Some("")), Some(""));
    for other in [
        None,
        Some("provider_turn_failed"),
        Some("insufficient_credits "),
    ] {
        assert_eq!(credit_refusal_prompt(other, Some("prompt-original")), None);
    }
}
