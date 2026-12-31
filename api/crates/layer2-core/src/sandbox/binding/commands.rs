use super::{BindingConversation, BindingConversationAuthority, BindingPrincipal, ProviderBinding};
use crate::sandbox::agent_io::{
    AgentActor, AgentAuthorizationRevision, AgentCommandEnvelope, AgentSourceKind,
    CommandLedgerError, CommandReservation,
};
use crate::sandbox::store::SandboxStoreError;
use cma_sandbox_domain::binding::authority_rules::retained_binding_authority_matches;
use cma_sandbox_domain::command_parent::{
    binding_command_matches, unbound_command_authority_allowed, BindingAdmission,
    BindingCommandIdentity,
};

impl BindingPrincipal {
    pub fn command_authority(&self) -> AgentAuthorizationRevision {
        authority(self.binding_id(), self.generation())
    }
}

impl BindingConversationAuthority {
    pub fn command_authority(&self) -> AgentAuthorizationRevision {
        authority(&self.binding.binding_id, self.binding.generation)
    }
    /// The store supplies both records from its locked state/transaction. The
    /// parent write serializes this observation with all conversation changes.
    // formal: core — Validate the parent and child in order, then apply the retained authority rule. | binding::authority_rules::retained_binding_authority_matches
    pub fn require_current(
        &self,
        binding: &ProviderBinding,
        conversation: &BindingConversation,
    ) -> Result<(), SandboxStoreError> {
        binding.validate().map_err(SandboxStoreError::Corrupt)?;
        conversation
            .validate()
            .map_err(SandboxStoreError::Corrupt)?;
        if !retained_binding_authority_matches(
            &self.binding,
            &self.conversation,
            binding,
            conversation,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(())
    }

    // formal: core — Apply current retained authority and check the command's exact owner, actor and binding scope. | command_parent::binding_command_matches
    pub fn require_command(
        &self,
        envelope: &AgentCommandEnvelope,
    ) -> Result<(), CommandLedgerError> {
        self.require_current(&self.binding, &self.conversation)
            .map_err(|_| CommandLedgerError::Conflict)?;
        let authority = self.command_authority();
        let expected = BindingAdmission {
            provider_conversation: &self.conversation.conversation_id,
            binding_authority: &authority.authority_id,
            generation: self.binding.generation,
            agent_id: self.conversation.agent_id.as_str(),
            subject: self.binding.owner.as_str(),
        };
        let observed = BindingCommandIdentity {
            provider_conversation: envelope.command.external_event().map(|context| {
                context
                    .provider_conversation_id
                    .as_deref()
                    .unwrap_or(&context.conversation_id)
            }),
            authority_id: &envelope.authorization.authority_id,
            grant_revision: envelope.authorization.grant_revision,
            policy_revision: envelope.authorization.policy_revision,
            has_replay_principal: envelope.authorization.replay_principal.is_some(),
            agent_id: envelope.agent_id.as_str(),
            api_actor_without_delegation: match &envelope.actor {
                AgentActor::Api {
                    subject,
                    delegation_id: None,
                } => Some(subject.as_str()),
                _ => None,
            },
            api_source: envelope.source.kind == AgentSourceKind::Api,
        };
        if !binding_command_matches(
            expected,
            observed,
            &self.binding.resource_owner(),
            &envelope.owner,
        ) {
            return Err(CommandLedgerError::Invalid);
        }
        Ok(())
    }
}

impl CommandReservation {
    // formal: core — Apply binding proof when present and check the reserved namespace when absent. | command_parent::unbound_command_authority_allowed
    pub(crate) fn validate_binding(&self) -> Result<(), CommandLedgerError> {
        if let Some(proof) = &self.binding {
            return proof.require_command(&self.envelope);
        }
        if unbound_command_authority_allowed(
            self.envelope.authorization.authority_id.as_bytes(),
            self.envelope.command.external_event().is_some(),
        ) {
            Ok(())
        } else {
            Err(CommandLedgerError::Invalid)
        }
    }
}

fn authority(id: &str, generation: u64) -> AgentAuthorizationRevision {
    AgentAuthorizationRevision {
        replay_principal: None,
        authority_id: format!("binding:{id}"),
        policy_revision: 1,
        grant_revision: Some(generation),
    }
}
