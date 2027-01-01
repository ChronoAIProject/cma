use cma_sandbox_domain::agent::selection::*;
use cma_sandbox_domain::agent_operation::{AgentOperationDelivery, AgentOperationKind};
use cma_sandbox_domain::profiles::{PermissionLevel, ThinkingEffort};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_effective_settings(model: &str, prompt: &str) {
    let saved = SettingsView {
        model, reasoning_effort: ThinkingEffort::Low, permission_mode: PermissionLevel::Autonomous, system_prompt: Some(prompt),
    };
    let profile = ProfileDefaults {
        model: None, reasoning_effort: ThinkingEffort::High, permission_mode: PermissionLevel::Guarded,
    };
    let kept = effective_settings(Some(saved), profile);
    let default = effective_settings(None, profile);
    let ghost own = default.model@.len() == 0 && default.reasoning_effort is High && default.permission_mode is Guarded && default.system_prompt is None;
    assert(kept == saved && own); // checks effective_settings_rule with agent_selection_client::check_effective_settings in agent_record::saved_settings_replace_the_profile_as_a_whole
}

pub fn check_named_model(model: &str, empty: &str)
    requires model.spec_bytes().len() > 0, empty.spec_bytes().len() == 0,
{
    let named = named_model(model);
    let unnamed = named_model(empty);
    assert(named == Some(model) && unnamed is None); // checks named_model_rule with agent_selection_client::check_named_model in agent_record::an_empty_model_name_is_no_choice
}

pub fn check_effective_prompt(saved: &str, profile: &str) {
    let kept = effective_prompt(Some(saved), profile);
    let default = effective_prompt(None, profile);
    assert(kept == saved && default == profile); // checks effective_prompt_rule with agent_selection_client::check_effective_prompt in agent_record::a_saved_prompt_replaces_the_profile_prompt
}

pub fn check_settings_replay() {
    let fenced = settings_await_replay(AgentOperationKind::UpdateSettings, AgentOperationDelivery::DispatchFenced);
    let recovering = settings_await_replay(AgentOperationKind::UpdateSettings, AgentOperationDelivery::RecoveryRequired);
    let written = settings_await_replay(AgentOperationKind::UpdateSettings, AgentOperationDelivery::WriteConfirmed);
    let context = settings_await_replay(AgentOperationKind::RefreshContext, AgentOperationDelivery::DispatchFenced);
    assert(fenced && recovering && !written && !context); // checks settings_replay_rule with agent_selection_client::check_settings_replay in agent_record::only_its_own_unconfirmed_operation_is_replayed
}

pub fn check_context_replay() {
    let fenced = context_awaits_replay(AgentOperationKind::RefreshContext, AgentOperationDelivery::DispatchFenced);
    let recovering = context_awaits_replay(AgentOperationKind::RefreshContext, AgentOperationDelivery::RecoveryRequired);
    let lost = context_awaits_replay(AgentOperationKind::RefreshContext, AgentOperationDelivery::RuntimeLost);
    let settings = context_awaits_replay(AgentOperationKind::UpdateSettings, AgentOperationDelivery::DispatchFenced);
    assert(fenced && recovering && !lost && !settings); // checks context_replay_rule with agent_selection_client::check_context_replay in agent_record::only_its_own_unconfirmed_operation_is_replayed
}

} // verus!
