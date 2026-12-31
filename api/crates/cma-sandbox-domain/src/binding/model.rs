use super::profile::{first_retained_skill_update, same_retained_runtime_configuration};
use super::{
    validation::{conversation_identity_allowed, ConversationIdentity},
    BindingProfilePlan,
};
use cma_types::{seconds_from_rfc3339, AgentId, SandboxId, SubjectId, WorkspaceId, WorktreeId};

pub use super::validation::{valid_id, BINDING_CONFORMANCE_LEVEL};
pub const EXISTING_AGENT_CONVERSATION: &str = "existing_agent";

pub use super::model_identity::{
    next_retained_binding_revision, plan_binding_conversation_start,
    retained_binding_fields_allowed, retained_binding_lifecycle_allowed,
    retained_binding_reconfigure_allowed, same_provider_binding, BindingConversationStart,
    BindingState, BindingWork, ExistingBindingAgent, PreviousBindingEnvironment, ProviderBinding,
};

impl ProviderBinding {
    // formal: core — Forward the original constructor arguments with an absent tool endpoint to new_with_tool_endpoint.
    pub fn new(
        binding_id: String,
        manager: SubjectId,
        profile: BindingProfilePlan,
        key_sha256: String,
        at: String,
    ) -> Result<Self, String> {
        Self::new_with_tool_endpoint(binding_id, manager, profile, key_sha256, None, at)
    }

    // formal: open — Prove initial state, work stage and the exact generated record fields.
    pub fn new_with_tool_endpoint(
        binding_id: String,
        manager: SubjectId,
        profile: BindingProfilePlan,
        key_sha256: String,
        tool_endpoint: Option<String>,
        at: String,
    ) -> Result<Self, String> {
        let (state, work) = if profile.environment.is_some() {
            (BindingState::Provisioning, BindingWork::AwaitingCredential)
        } else {
            (
                BindingState::Failed {
                    reason: "environment is required".into(),
                },
                BindingWork::Idle,
            )
        };
        let result = Self {
            binding_id,
            reset_format: None,
            existing_agent: None,
            manager,
            owner: profile.owner.clone(),
            profile_digest: profile.profile_digest.clone(),
            sandbox_id: SandboxId::generate(),
            workspace_id: WorkspaceId::generate(),
            state,
            level: BINDING_CONFORMANCE_LEVEL,
            honoured: profile.honoured.clone(),
            refused: profile.refused.clone(),
            profile,
            key_sha256,
            tool_endpoint,
            generation: 1,
            generation_guard: None,
            work,
            previous: None,
            created_at: at.clone(),
            updated_at: at,
            revision: 1,
        };
        result.validate()?;
        Ok(result)
    }

    // formal: core — Check retained binding fields before parsing timestamps and applying the lifecycle rule. | binding::model_identity::retained_binding_fields_allowed
    pub fn validate(&self) -> Result<(), String> {
        if !retained_binding_fields_allowed(self)
            || !retained_binding_lifecycle_allowed(
                self,
                seconds_from_rfc3339(&self.created_at).zip(seconds_from_rfc3339(&self.updated_at)),
            )
        {
            return Err("invalid provider binding record".into());
        }
        Ok(())
    }

    // formal: no decision — Carry the original binding ID and tool endpoint.
    pub fn credential_source(&self) -> crate::credential::SandboxCredentialSource {
        crate::credential::SandboxCredentialSource::Binding {
            binding_id: self.binding_id.clone(),
            tool_endpoint: self.tool_endpoint.clone(),
        }
    }

    /// Binding-owned runtime configuration is pinned. A PUT cannot replace the
    /// retained hierarchy or conversation to apply a changed configuration.
    // formal: core — Apply the exact retained runtime configuration comparison. | binding::profile::same_retained_runtime_configuration
    pub fn retains_runtime_configuration(&self, profile: &BindingProfilePlan) -> bool {
        same_retained_runtime_configuration(&self.profile, profile)
    }

    // formal: core — Select the first exact skill-version change for the retained ordered list. | binding::profile::first_retained_skill_update
    pub fn skill_version_update(
        &self,
        profile: &BindingProfilePlan,
    ) -> Option<(String, String, String)> {
        first_retained_skill_update(&self.profile, profile)
    }

    /// Metadata and input policy updates retain the generation. Runtime configuration
    /// updates require a separately proved continuity-preserving operation.
    // formal: core — Check retained reconfiguration authority before copying metadata and advancing. | binding::model_identity::retained_binding_reconfigure_allowed
    pub fn reconfigure(
        &self,
        profile: BindingProfilePlan,
        key_sha256: String,
        at: String,
    ) -> Result<Self, String> {
        if !retained_binding_reconfigure_allowed(self, &profile, key_sha256.as_str()) {
            return Err("binding update cannot preserve its retained runtime configuration".into());
        }
        let mut next = self.clone();
        next.profile_digest = profile.profile_digest.clone();
        next.honoured = profile.honoured.clone();
        next.refused = profile.refused.clone();
        next.profile = profile;
        next.advance_revision(at)?;
        Ok(next)
    }

    // formal: core — Apply the checked successor and requested timestamp before revalidation. | binding::model_identity::next_retained_binding_revision
    pub fn advance_revision(&mut self, at: String) -> Result<(), String> {
        self.revision =
            next_retained_binding_revision(self.revision).ok_or("binding revision exhausted")?;
        self.updated_at = at;
        self.validate()
    }
}

pub use super::conversation_identity::{BindingConversation, BindingConversationState};

impl BindingConversation {
    // formal: core — Apply the Ready-only plan, observe generated IDs when needed and validate the record. | binding::model_identity::plan_binding_conversation_start
    pub fn new(
        binding: &ProviderBinding,
        conversation_id: String,
        at: String,
    ) -> Result<Self, String> {
        let plan = plan_binding_conversation_start(binding).ok_or("binding is not ready")?;
        let (borrowed, existing, conversation_id, state) = match plan {
            BindingConversationStart::Borrowed(existing) => (
                true,
                Some(existing),
                EXISTING_AGENT_CONVERSATION.into(),
                BindingConversationState::Ready,
            ),
            BindingConversationStart::Provision => (
                false,
                None,
                conversation_id,
                BindingConversationState::Provisioning,
            ),
        };
        let result = Self {
            binding_id: binding.binding_id.clone(),
            profile_transfer: None,
            borrowed,
            generation: binding.generation,
            conversation_id,
            owner: binding.owner.clone(),
            sandbox_id: binding.sandbox_id.clone(),
            workspace_id: binding.workspace_id.clone(),
            agent_id: existing.map_or_else(AgentId::generate, |agent| agent.agent_id.clone()),
            worktree_id: existing
                .map_or_else(WorktreeId::generate, |agent| agent.worktree_id.clone()),
            state,
            created_at: at.clone(),
            updated_at: at,
            revision: 1,
        };
        result.validate()?;
        Ok(result)
    }

    // formal: core — Check the observed identity and timestamps before validating any attached transfer receipt. | binding::validation::conversation_identity_allowed
    pub fn validate(&self) -> Result<(), String> {
        if !conversation_identity_allowed(ConversationIdentity {
            binding: &self.binding_id,
            conversation: &self.conversation_id,
            generation: self.generation,
            revision: self.revision,
            owner: self.owner.as_str(),
            sandbox: self.sandbox_id.as_str(),
            workspace: self.workspace_id.as_str(),
            agent: self.agent_id.as_str(),
            worktree: self.worktree_id.as_str(),
            timestamps: seconds_from_rfc3339(&self.created_at)
                .zip(seconds_from_rfc3339(&self.updated_at)),
        }) {
            return Err("invalid binding conversation record".into());
        }
        if let Some(transfer) = &self.profile_transfer {
            transfer.validate_source(self)?;
        }
        Ok(())
    }
}

impl BindingConversation {
    // formal: open — Prove the exact retained digest tuple and result namespace.
    pub fn creation_key(&self) -> Result<String, crate::store::SandboxStoreError> {
        cma_types::content_digest(&(&self.binding_id, self.generation, &self.conversation_id))
            .map(|hash| format!("binding:{hash}"))
            .map_err(|_| {
                crate::store::SandboxStoreError::Corrupt("content_not_serializable: content".into())
            })
    }
}
