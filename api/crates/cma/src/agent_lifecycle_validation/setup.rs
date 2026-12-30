//! Project admitted setup inputs from the existing Layer 1 and stored types.
use super::*;
use cma_sandbox_ops::lifecycle_setup as messages;
use cma_sandbox_ops::lifecycle_setup_rules::{first_message_source, FirstMessageSource};

fn repository_json(request: &AgentLifecycleCreateRequest) -> Option<String> {
    // JSON quotation keeps user-supplied URL/ref data distinct from instructions.
    request
        .repository
        .as_ref()
        .map(|repository| serde_json::to_string(repository).expect("repository is serializable"))
}

pub(in crate::agent_lifecycle) fn setup_message(request: &AgentLifecycleCreateRequest) -> String {
    messages::setup_message_for(
        false,
        request.machine_included,
        repository_json(request).as_deref(),
    )
}

pub(in crate::agent_lifecycle) fn public_repository_setup_message(
    request: &AgentLifecycleCreateRequest,
) -> String {
    messages::setup_message_for(true, request.machine_included, None)
}

pub(in crate::agent_lifecycle) fn first_message(request: &AgentLifecycleCreateRequest) -> String {
    messages::first_message(repository_json(request).as_deref())
}

pub(in crate::agent_lifecycle) fn admitted_first_message(
    input: &crate::store::LifecycleInput,
) -> Option<String> {
    match first_message_source(
        input.request.initial_message.is_some(),
        input.setup_message.is_some(),
        matches!(
            input.behavior,
            LifecycleBehavior::RepositoryChoice | LifecycleBehavior::PublicRepository
        ),
        input.behavior.uses_repository_profile(),
    ) {
        FirstMessageSource::Initial => input.request.initial_message.clone(),
        FirstMessageSource::Captured => input.setup_message.clone(),
        FirstMessageSource::LegacyBuilder => Some(first_message(&input.request)),
        FirstMessageSource::None => None,
    }
}

pub(in crate::agent_lifecycle) fn first_message_purpose(
    request: &AgentLifecycleCreateRequest,
) -> layer2_core::sandbox::FirstMessagePurpose {
    if request.initial_message.is_some() {
        layer2_core::sandbox::FirstMessagePurpose::Task
    } else {
        layer2_core::sandbox::FirstMessagePurpose::Setup
    }
}
