use super::endpoint::tool_endpoint_rule;
use super::profile_rules::binding_queue_lifetime_rule;
use super::retained_authority::binding_generation_guard_rule;
use super::validation::{binding_digest_byte, binding_id_byte, tagged_binding_digest_rule};
use vstd::utf8::encode_utf8;

use super::profile::{binding_profile_equality_rule, binding_sender_context_rule, honoured_fields_match, refused_fields_match, retained_runtime_configuration_rule};
use crate::profiles::agent::retained_optional_text;

verus! {

pub enum RetainedBindingState {
    Provisioning,
    Ready,
    Failed(Seq<char>),
    Retired,
}

pub open spec fn retained_binding_state(state: &BindingState) -> RetainedBindingState {
    match state {
        BindingState::Provisioning => RetainedBindingState::Provisioning,
        BindingState::Ready => RetainedBindingState::Ready,
        BindingState::Failed { reason } => RetainedBindingState::Failed(reason@),
        BindingState::Retired => RetainedBindingState::Retired,
    }
}

pub open spec fn binding_subjects(binding: &ProviderBinding)
    -> (Seq<char>, Seq<char>, Seq<char>, Seq<char>, Seq<char>, Option<(Seq<char>, Seq<char>)>)
{
    let borrowed = match &binding.existing_agent {
        None => None,
        Some(agent) => Some((agent.agent_id.0@, agent.worktree_id.0@)),
    };
    (binding.binding_id@, binding.manager.0@, binding.owner.0@,
        binding.sandbox_id.0@, binding.workspace_id.0@, borrowed)
}

pub open spec fn retained_reset_format(format: Option<ConversationResetFormat>) -> Option<()> {
    match format {
        None => None,
        Some(ConversationResetFormat::V1) => Some(()),
    }
}

pub open spec fn binding_custody(binding: &ProviderBinding)
    -> (Option<()>, Option<(u64, Seq<char>)>,
        Option<(u64, Seq<char>, Seq<char>, bool)>, RetainedBindingState, BindingWork)
{
    let guard = match &binding.generation_guard {
        None => None,
        Some(guard) => Some((guard.generation, guard.operation_id@)),
    };
    let previous = match &binding.previous {
        None => None,
        Some(previous) => Some((previous.generation, previous.sandbox_id.0@,
            previous.workspace_id.0@, previous.retire_sandbox)),
    };
    (retained_reset_format(binding.reset_format), guard, previous, retained_binding_state(&binding.state), binding.work)
}

pub open spec fn binding_version(binding: &ProviderBinding) -> (u64, u64, Seq<char>, Seq<char>) {
    (binding.generation, binding.revision, binding.created_at@, binding.updated_at@)
}

pub open spec fn binding_configuration(binding: &ProviderBinding)
    -> (Seq<char>, Seq<char>, Option<Seq<char>>, u8)
{
    (binding.profile_digest@, binding.key_sha256@,
        retained_optional_text(&binding.tool_endpoint), binding.level)
}

pub open spec fn provider_binding_equality_rule(
    left: &ProviderBinding, right: &ProviderBinding, equal: bool,
) -> bool {
    equal == (binding_subjects(left) == binding_subjects(right)
        && binding_custody(left) == binding_custody(right)
        && binding_version(left) == binding_version(right)
        && binding_configuration(left) == binding_configuration(right)
        && honoured_fields_match(left.honoured@, right.honoured@)
        && refused_fields_match(left.refused@, right.refused@)
        && binding_profile_equality_rule(&left.profile, &right.profile, true))
}

pub open spec fn retained_binding_lifecycle_rule(
    binding: &ProviderBinding, timestamps: Option<(u64, u64)>, valid: bool,
) -> bool {
    let chronological = match timestamps {
        Some((created, updated)) => created <= updated,
        None => false,
    };
    let generation_history = match &binding.previous {
        None => true,
        Some(previous) => previous.generation < binding.generation,
    };
    let borrowed = match &binding.existing_agent {
        None => true,
        Some(agent) => agent.agent_id.0@.len() > 0 && agent.worktree_id.0@.len() > 0
            && binding.level == 1 && binding.previous is None
            && (binding.state is Ready || binding.state is Retired)
            && (binding.work is Idle || binding.work is RetireCurrentConversations),
    };
    let stage = match binding.state {
        BindingState::Ready => binding.work is Idle && binding.previous is None,
        BindingState::Provisioning => !(binding.work is Idle) && binding.profile.environment is Some,
        _ => true,
    };
    valid == (binding.generation > 0 && binding.revision > 0 && 1 <= binding.level <= 2
        && chronological && generation_history && borrowed && stage)
}

pub open spec fn retained_binding_owner_rule(binding: &ProviderBinding, owner: &ResourceOwner) -> bool {
    match owner {
        ResourceOwner::Person { subject } => !binding.profile.organization_owned && subject.0@ == binding.owner.0@,
        ResourceOwner::Organization { subject } => binding.profile.organization_owned && subject.0@ == binding.owner.0@,
    }
}

pub open spec fn retained_binding_fields_rule(binding: &ProviderBinding, valid: bool) -> bool {
    let id = encode_utf8(binding.binding_id@);
    let key_digest = encode_utf8(binding.key_sha256@);
    let identity = 1 <= id.len() <= 128
        && (forall|i: int| 0 <= i < id.len() ==> binding_id_byte(#[trigger] id[i]))
        && binding.manager.0@.len() > 0 && binding.owner.0@.len() > 0
        && binding.owner.0@ == binding.profile.owner.0@
        && binding.profile_digest@ == binding.profile.profile_digest@
        && key_digest.len() == 64
        && (forall|i: int| 0 <= i < key_digest.len() ==> binding_digest_byte(#[trigger] key_digest[i]));
    let endpoints = match &binding.tool_endpoint {
        Some(value) => tool_endpoint_rule(value@, true),
        None => true,
    };
    let guard = match &binding.generation_guard {
        Some(guard) => binding_generation_guard_rule(guard, binding.generation, true),
        None => true,
    };
    let profile = &binding.profile;
    let configuration = match &profile.configuration_digest {
        Some(value) => tagged_binding_digest_rule(encode_utf8(value@), true),
        None => true,
    };
    valid == (identity && tagged_binding_digest_rule(encode_utf8(binding.profile_digest@), true)
        && endpoints && guard && configuration
        && binding_queue_lifetime_rule(profile.queue_lifetime_seconds, true)
        && honoured_fields_match(binding.honoured@, profile.honoured@)
        && refused_fields_match(binding.refused@, profile.refused@)
        && binding.sandbox_id.0@.len() > 0
        && binding.workspace_id.0@.len() > 0)
}

pub open spec fn binding_configuration_text(profile: &BindingProfilePlan) -> Seq<char> {
    match &profile.configuration_digest {
        Some(value) => value@,
        None => profile.profile_digest@,
    }
}

pub open spec fn retained_binding_reconfigure_rule(
    binding: &ProviderBinding, profile: &BindingProfilePlan, key: &str, valid: bool,
) -> bool {
    let current = &binding.profile;
    let unchanged_input = current.queue_lifetime_seconds == profile.queue_lifetime_seconds
        && (binding_sender_context_rule(current, true) == binding_sender_context_rule(profile, true));
    let borrowed = binding.existing_agent is Some ==> (
        binding_configuration_text(current) == binding_configuration_text(profile) && !unchanged_input
    );
    valid == (borrowed && binding.state is Ready && binding.work is Idle && binding.previous is None
        && retained_runtime_configuration_rule(current, profile, true)
        && binding.key_sha256@ == key@)
}

pub open spec fn retained_binding_revision_rule(current: u64, next: Option<u64>) -> bool {
    match next {
        Some(revision) => revision as int == current as int + 1,
        None => current == u64::MAX,
    }
}

pub open spec fn binding_conversation_start_rule(
    binding: &ProviderBinding,
    plan: Option<BindingConversationStart<'_>>,
) -> bool {
    match plan {
        None => !(binding.state is Ready),
        Some(BindingConversationStart::Provision) => binding.state is Ready && binding.existing_agent is None,
        Some(BindingConversationStart::Borrowed(agent)) => binding.state is Ready
            && match &binding.existing_agent {
                None => false,
                Some(original) => agent.agent_id.0@ == original.agent_id.0@
                    && agent.worktree_id.0@ == original.worktree_id.0@,
            },
    }
}

pub open spec fn binding_initial_stage_rule(
    profile: &BindingProfilePlan, plan: &(BindingState, BindingWork),
) -> bool {
    if profile.environment is Some {
        plan.0 is Provisioning && plan.1 is AwaitingCredential
    } else {
        &&& plan.1 is Idle
        &&& match &plan.0 {
            BindingState::Failed { reason } => reason@ == "environment is required"@,
            _ => false,
        }
    }
}

}
