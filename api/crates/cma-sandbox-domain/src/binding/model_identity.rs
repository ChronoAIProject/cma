use super::endpoint::valid_tool_endpoint;
use cma_types::{
    resource_access::ResourceOwner, AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId,
};
use serde::{Deserialize, Serialize};

use super::profile::{
    same_binding_negotiation, same_binding_profile, same_retained_runtime_configuration,
    valid_queue_lifetime, BindingFieldRefusal, BindingProfilePlan,
};
use super::retained_authority::{BindingGenerationGuard, ConversationResetFormat};
use super::validation::{
    lifecycle_allowed, provider_binding_identity_allowed, valid_tagged_sha256, Lifecycle,
    ProviderBindingIdentity, State, Work,
};
use crate::profiles::workspace::same_location_text;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("model_identity_spec.rs");

/// Borrowed hierarchy is validated by CMA; channel retirement only revokes this
/// association and never owns the existing Agent's resource lifecycle.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ExistingBindingAgent {
    pub agent_id: AgentId,
    pub worktree_id: WorktreeId,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(
    not(verus_keep_ghost),
    serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)
)]
pub enum BindingState {
    Provisioning,
    Ready,
    Failed { reason: String },
    Retired,
}

/// Durable work remains discoverable after a control-plane restart. Credential
/// admission is completed before acknowledging the initial caller request.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum BindingWork {
    AwaitingCredential,
    DeliverCredential,
    RetirePreviousConversations,
    RetirePreviousSandbox,
    ProvisionSandbox,
    ProvisionWorkspace,
    RetireCurrentConversations,
    RetireCurrentSandbox,
    Idle,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PreviousBindingEnvironment {
    pub generation: u64,
    pub sandbox_id: SandboxId,
    pub workspace_id: WorkspaceId,
    /// Only compatible immutable environment and credential snapshots can reuse
    /// the parent; old conversation Agents are retired in either case.
    pub retire_sandbox: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct ProviderBinding {
    pub binding_id: String,
    /// Promoted atomically with reset state; predecessors reject this strict record.
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "reset_format"
        )
    )]
    pub reset_format: Option<ConversationResetFormat>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub existing_agent: Option<ExistingBindingAgent>,
    /// The management principal is independent of the resource owner.
    pub manager: SubjectId,
    pub owner: SubjectId,
    pub profile_digest: String,
    pub sandbox_id: SandboxId,
    pub workspace_id: WorkspaceId,
    pub state: BindingState,
    pub level: u8,
    pub honoured: Vec<String>,
    pub refused: Vec<BindingFieldRefusal>,
    pub profile: BindingProfilePlan,
    pub key_sha256: String,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub tool_endpoint: Option<String>,
    pub generation: u64,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub generation_guard: Option<BindingGenerationGuard>,
    pub work: BindingWork,
    pub previous: Option<PreviousBindingEnvironment>,
    pub created_at: String,
    pub updated_at: String,
    pub revision: u64,
}

#[cfg(not(verus_keep_ghost))]
// formal: no decision — Decode the strict retained reset marker and wrap its exact value.
fn reset_format<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ConversationResetFormat>, D::Error> {
    ConversationResetFormat::deserialize(deserializer).map(Some)
}

impl PartialEq for ProviderBinding {
    // formal: core — Compare every field of the retained binding. | binding::model_identity::same_provider_binding
    fn eq(&self, other: &Self) -> bool {
        same_provider_binding(self, other)
    }
}

/// Compare the complete binding as stored, including old custody and the original profile.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures provider_binding_equality_rule(left, right, equal)))]
pub fn same_provider_binding(left: &ProviderBinding, right: &ProviderBinding) -> bool {
    let same_state = match (&left.state, &right.state) {
        (BindingState::Provisioning, BindingState::Provisioning)
        | (BindingState::Ready, BindingState::Ready)
        | (BindingState::Retired, BindingState::Retired) => true,
        (BindingState::Failed { reason: left }, BindingState::Failed { reason: right }) => {
            left.as_str() == right.as_str()
        }
        _ => false,
    };
    let same_borrowed_agent = match (&left.existing_agent, &right.existing_agent) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.agent_id.as_str() == right.agent_id.as_str()
                && left.worktree_id.as_str() == right.worktree_id.as_str()
        }
        _ => false,
    };
    let same_previous = match (&left.previous, &right.previous) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.generation == right.generation
                && left.sandbox_id.as_str() == right.sandbox_id.as_str()
                && left.workspace_id.as_str() == right.workspace_id.as_str()
                && left.retire_sandbox == right.retire_sandbox
        }
        _ => false,
    };
    let same_guard = match (&left.generation_guard, &right.generation_guard) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.generation == right.generation
                && left.operation_id.as_str() == right.operation_id.as_str()
        }
        _ => false,
    };
    let same_subjects = same_borrowed_agent
        && left.binding_id.as_str() == right.binding_id.as_str()
        && left.manager.as_str() == right.manager.as_str()
        && left.owner.as_str() == right.owner.as_str()
        && left.sandbox_id.as_str() == right.sandbox_id.as_str()
        && left.workspace_id.as_str() == right.workspace_id.as_str();
    let same_reset =
        match (left.reset_format, right.reset_format) {
            (None, None)
            | (Some(ConversationResetFormat::V1), Some(ConversationResetFormat::V1)) => true,
            (None, Some(ConversationResetFormat::V1))
            | (Some(ConversationResetFormat::V1), None) => false,
        };
    let same_work = left.work as u8 == right.work as u8;
    let same_custody = same_state && same_previous && same_guard && same_reset && same_work;
    let same_version = left.generation == right.generation
        && left.created_at.as_str() == right.created_at.as_str()
        && left.updated_at.as_str() == right.updated_at.as_str()
        && left.revision == right.revision;
    let same_configuration = left.profile_digest.as_str() == right.profile_digest.as_str()
        && left.key_sha256.as_str() == right.key_sha256.as_str()
        && left.level == right.level
        && same_location_text(&left.tool_endpoint, &right.tool_endpoint);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(same_state == (retained_binding_state(&left.state) == retained_binding_state(&right.state)));
        assert(same_borrowed_agent == (binding_subjects(left).5 == binding_subjects(right).5));
        assert(same_previous == (binding_custody(left).2 == binding_custody(right).2));
        assert(same_guard == (binding_custody(left).1 == binding_custody(right).1));
        assert(same_subjects == (binding_subjects(left) == binding_subjects(right)));
        assert(same_reset == (retained_reset_format(left.reset_format) == retained_reset_format(right.reset_format)));
        assert(same_work == (left.work == right.work));
        assert(same_custody == (binding_custody(left) == binding_custody(right)));
        assert(same_version == (binding_version(left) == binding_version(right)));
        assert(same_configuration == (binding_configuration(left) == binding_configuration(right)));
    }
    if !(same_subjects && same_custody && same_version && same_configuration) {
        return false;
    }
    let same_negotiation = same_binding_negotiation(
        &left.honoured,
        &right.honoured,
        &left.refused,
        &right.refused,
    );
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(same_negotiation == (honoured_fields_match(left.honoured@, right.honoured@)
            && refused_fields_match(left.refused@, right.refused@)));
    }
    same_negotiation && same_binding_profile(&left.profile, &right.profile)
}

/// Validate the retained lifecycle against the already parsed timestamp pair.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_binding_lifecycle_rule(binding, timestamps, valid)))]
pub fn retained_binding_lifecycle_allowed(
    binding: &ProviderBinding,
    timestamps: Option<(u64, u64)>,
) -> bool {
    let previous = match &binding.previous {
        Some(previous) => Some(previous.generation),
        None => None,
    };
    let borrowed_agent = match &binding.existing_agent {
        Some(agent) => Some((agent.agent_id.as_str(), agent.worktree_id.as_str())),
        None => None,
    };
    lifecycle_allowed(Lifecycle {
        generation: binding.generation,
        revision: binding.revision,
        level: binding.level,
        previous,
        borrowed_agent,
        state: match binding.state {
            BindingState::Provisioning => State::Provisioning,
            BindingState::Ready => State::Ready,
            BindingState::Failed { .. } => State::Failed,
            BindingState::Retired => State::Retired,
        },
        work: match binding.work {
            BindingWork::Idle => Work::Idle,
            BindingWork::RetireCurrentConversations => Work::RetireCurrentConversations,
            _ => Work::Other,
        },
        has_environment: binding.profile.environment.is_some(),
        timestamps,
    })
}

impl ProviderBinding {
    /// Owner kind is part of retained binding authority, independently of the
    /// subject string carried by a binding credential.
    #[cfg_attr(verus_keep_ghost, verus_spec(owner => ensures retained_binding_owner_rule(self, &owner)))]
    pub fn resource_owner(&self) -> ResourceOwner {
        let subject = SubjectId(self.owner.as_str().to_owned());
        if self.profile.organization_owned {
            ResourceOwner::Organization { subject }
        } else {
            ResourceOwner::Person { subject }
        }
    }
}

/// Check the retained binding fields before parsing its lifecycle timestamps.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_binding_fields_rule(binding, valid)))]
pub fn retained_binding_fields_allowed(binding: &ProviderBinding) -> bool {
    let profile = &binding.profile;
    if !provider_binding_identity_allowed(ProviderBindingIdentity {
        binding: binding.binding_id.as_str(),
        manager: binding.manager.as_str(),
        owner: binding.owner.as_str(),
        profile_owner: profile.owner.as_str(),
        profile_digest: profile.profile_digest.as_str(),
        retained_digest: binding.profile_digest.as_str(),
        key_digest: binding.key_sha256.as_str(),
    }) || !valid_tagged_sha256(binding.profile_digest.as_str().as_bytes())
    {
        return false;
    }
    if let Some(endpoint) = &binding.tool_endpoint {
        if !valid_tool_endpoint(endpoint.as_str()) {
            return false;
        }
    }
    if let Some(guard) = &binding.generation_guard {
        if !guard.valid(binding.generation) {
            return false;
        }
    }
    if !same_binding_negotiation(&binding.honoured, &profile.honoured, &[], &[])
        || !valid_queue_lifetime(profile.queue_lifetime_seconds)
    {
        return false;
    }
    if let Some(digest) = &profile.configuration_digest {
        if !valid_tagged_sha256(digest.as_str().as_bytes()) {
            return false;
        }
    }
    same_binding_negotiation(&[], &[], &binding.refused, &profile.refused)
        && !binding.sandbox_id.as_str().is_empty()
        && !binding.workspace_id.as_str().is_empty()
}

/// A metadata update must leave the existing runtime and credential authority intact.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures retained_binding_reconfigure_rule(binding, profile, key, valid)))]
pub fn retained_binding_reconfigure_allowed(
    binding: &ProviderBinding,
    profile: &BindingProfilePlan,
    key: &str,
) -> bool {
    if binding.existing_agent.is_some() {
        let current = &binding.profile;
        let original_digest = match &current.configuration_digest {
            Some(digest) => digest.as_str(),
            None => current.profile_digest.as_str(),
        };
        let requested_digest = match &profile.configuration_digest {
            Some(digest) => digest.as_str(),
            None => profile.profile_digest.as_str(),
        };
        if original_digest != requested_digest
            || (current.queue_lifetime_seconds == profile.queue_lifetime_seconds
                && current.verified_sender_context_enabled()
                    == profile.verified_sender_context_enabled())
        {
            return false;
        }
    }
    matches!(binding.state, BindingState::Ready)
        && matches!(binding.work, BindingWork::Idle)
        && binding.previous.is_none()
        && same_retained_runtime_configuration(&binding.profile, profile)
        && binding.key_sha256.as_str() == key
}

/// Advance exactly one revision, refusing an exhausted counter.
#[cfg_attr(verus_keep_ghost, verus_spec(next => ensures retained_binding_revision_rule(current, next)))]
pub fn next_retained_binding_revision(current: u64) -> Option<u64> {
    current.checked_add(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum BindingConversationStart<'a> {
    Borrowed(&'a ExistingBindingAgent),
    Provision,
}

/// Only a Ready binding can use retained custody or allocate a conversation.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures binding_conversation_start_rule(binding, plan)))]
pub fn plan_binding_conversation_start(
    binding: &ProviderBinding,
) -> Option<BindingConversationStart<'_>> {
    if !matches!(binding.state, BindingState::Ready) {
        return None;
    }
    Some(match &binding.existing_agent {
        Some(existing) => BindingConversationStart::Borrowed(existing),
        None => BindingConversationStart::Provision,
    })
}

/// Select the initial work using the retained environment observation.
#[cfg_attr(verus_keep_ghost, verus_spec(plan => ensures binding_initial_stage_rule(profile, &plan)))]
pub fn binding_initial_stage(profile: &BindingProfilePlan) -> (BindingState, BindingWork) {
    if profile.environment.is_some() {
        (BindingState::Provisioning, BindingWork::AwaitingCredential)
    } else {
        (
            BindingState::Failed {
                reason: "environment is required".to_owned(),
            },
            BindingWork::Idle,
        )
    }
}
