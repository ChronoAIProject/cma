use crate::profiles::agent::retained_optional_text;
use crate::turn_timeout::approval_checks::timeout_identifier_scalar;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn retained_agent_settings_rule(left: &AgentSettings, right: &AgentSettings, equal: bool) -> bool {
    equal == ((left.model@, left.reasoning_effort, left.permission_mode, retained_optional_text(&left.system_prompt))
        == (right.model@, right.reasoning_effort, right.permission_mode, retained_optional_text(&right.system_prompt)))
}

pub open spec fn agent_settings_model_text(model: Seq<char>) -> bool {
    &&& 0 < model.len()
    &&& encode_utf8(model).len() <= 256
    &&& !model[0].is_whitespace() && !model.last().is_whitespace()
    &&& forall|i: int| 0 <= i < model.len() ==> timeout_identifier_scalar(#[trigger] model[i])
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
    settings: &AgentSettings, result: Result<(), SandboxModelError>,
) -> bool {
    let model = agent_settings_model_text(settings.model@);
    let prompt = match &settings.system_prompt {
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

pub open spec fn runtime_choices_rule(
    effort: ThinkingEffort, permission: PermissionLevel, choices: (RuntimeEffort, RuntimePermission),
) -> bool {
    &&& choices.0 == match effort {
        ThinkingEffort::Minimal => RuntimeEffort::Minimal,
        ThinkingEffort::Low => RuntimeEffort::Low,
        ThinkingEffort::Medium => RuntimeEffort::Medium,
        ThinkingEffort::High => RuntimeEffort::High,
        ThinkingEffort::XHigh => RuntimeEffort::XHigh,
    }
    &&& choices.1 == match permission {
        PermissionLevel::Guarded => RuntimePermission::Guarded,
        PermissionLevel::Autonomous => RuntimePermission::Autonomous,
    }
}

} // verus!
