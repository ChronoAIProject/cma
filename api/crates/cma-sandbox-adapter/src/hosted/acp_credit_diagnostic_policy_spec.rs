verus! {

pub open spec fn credit_refusal_prompt_rule(
    capability: Option<&str>, prompt: Option<&str>, selected: Option<&str>,
) -> bool {
    let credit_refusal = capability is Some && capability->0@ == "insufficient_credits"@;
    &&& (selected is Some <==> credit_refusal)
    &&& (selected is Some && prompt is Some ==> selected->0@ == prompt->0@)
    &&& (selected is Some && prompt is None ==> selected->0@ == "unavailable"@)
}

}
