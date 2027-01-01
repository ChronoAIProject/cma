use vstd::utf8::encode_utf8;

verus! {

pub open spec fn settings_model_scalar(scalar: char) -> bool {
    32 <= scalar as u32 <= 126 || 160 <= scalar as u32
}

pub open spec fn agent_settings_model_text(model: Seq<char>) -> bool {
    &&& 0 < model.len()
    &&& encode_utf8(model).len() <= 256
    &&& !model[0].is_whitespace() && !model.last().is_whitespace()
    &&& forall|i: int| 0 <= i < model.len() ==> settings_model_scalar(#[trigger] model[i])
}

pub open spec fn agent_settings_model_rule(model: &str, valid: bool) -> bool {
    valid == agent_settings_model_text(model@)
}

pub open spec fn agent_settings_prompt_text(prompt: Seq<char>) -> bool {
    let bytes = encode_utf8(prompt);
    bytes.len() <= 32 * 1024 && forall|i: int| 0 <= i < bytes.len() ==> #[trigger] bytes[i] != 0
}

pub open spec fn agent_settings_prompt_rule(prompt: &str, valid: bool) -> bool {
    valid == agent_settings_prompt_text(prompt@)
}

pub open spec fn agent_settings_validation_rule(
    model: &str, prompt: Option<&str>, result: Result<(), SandboxModelError>,
) -> bool {
    let model = agent_settings_model_text(model@);
    let prompt = match prompt {
        None => true,
        Some(prompt) => agent_settings_prompt_text(prompt@),
    };
    match result {
        Ok(()) => model && prompt,
        Err(SandboxModelError::InvalidValue { field }) =>
            (field@ == "agent.settings.model"@ && !model)
            || (field@ == "agent.settings.system_prompt"@ && model && !prompt),
        _ => false,
    }
}

}
