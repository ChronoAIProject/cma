use cma_sandbox_domain::agent_work::{
    agent_open_effect, agent_process_effect, agent_retirement_local_effect, AgentEffect,
};
use vstd::prelude::*;

verus! {

pub fn check_agent_process_effect() {
    let opened = agent_process_effect(AgentEffect::OpenConversation);
    let closed = agent_process_effect(AgentEffect::CloseProcess);
    assert(opened && closed); // checks agent_process_effect_rule with agent_effect_client::check_agent_process_effect in ordinary_work_facts::retained_effects_keep_classification_and_wire_tags
}

pub fn check_agent_open_effect() {
    let opened = agent_open_effect(AgentEffect::OpenConversation);
    let closed = agent_open_effect(AgentEffect::CloseProcess);
    assert(opened && !closed); // checks agent_open_effect_rule with agent_effect_client::check_agent_open_effect in ordinary_work_facts::retained_effects_keep_classification_and_wire_tags
}

pub fn check_agent_retirement_local_effect() {
    let local = agent_retirement_local_effect(AgentEffect::MaterializeHome);
    let process = agent_retirement_local_effect(AgentEffect::CloseProcess);
    assert(local && !process); // checks agent_retirement_local_effect_rule with agent_effect_client::check_agent_retirement_local_effect in ordinary_work_facts::retained_effects_keep_classification_and_wire_tags
}

}
