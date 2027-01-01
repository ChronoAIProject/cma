use cma_sandbox_domain::agent_setting_record::{
    valid_agent_settings_model, valid_agent_settings_prompt, AgentSettings,
};
use cma_sandbox_domain::SandboxModelError;
use vstd::prelude::*;
use vstd::string::is_ascii_spec_bytes;

verus! {

pub fn check_settings_model() {
    let trailing_space = valid_agent_settings_model("a ");
    proof {
        reveal_strlit("a ");
        assert("a "@.last().is_whitespace());
    }
    assert(!trailing_space); // checks agent_settings_model_rule with agent_settings_validation_client::check_settings_model in agent_conversation_settings::settings_validation_preserves_order_and_exact_limits
}

pub fn check_settings_prompt() {
    let nul = valid_agent_settings_prompt("\0");
    proof {
        reveal_strlit("\0");
        is_ascii_spec_bytes("\0");
        let bytes = vstd::utf8::encode_utf8("\0"@);
        assert(bytes =~= seq![0u8]);
        assert(!cma_sandbox_domain::agent_setting_record::agent_settings_prompt_text("\0"@)) by {
            assert(bytes.len() == 1 && bytes[0] == 0);
        }
    }
    assert(!nul); // checks agent_settings_prompt_rule with agent_settings_validation_client::check_settings_prompt in agent_conversation_settings::settings_validation_preserves_order_and_exact_limits
}

pub fn check_agent_settings_validation(settings: &AgentSettings)
    requires settings.model@.len() == 0,
{
    let result = settings.validate();
    proof { reveal_strlit("agent.settings.model"); }
    assert(match result { Err(SandboxModelError::InvalidValue { field }) => field@ == "agent.settings.model"@, _ => false }); // checks agent_settings_validation_rule with agent_settings_validation_client::check_agent_settings_validation in agent_conversation_settings::settings_validation_preserves_order_and_exact_limits
}

}
