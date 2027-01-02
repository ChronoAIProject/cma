use super::{
    BindingConversation, BindingConversationAuthority, BindingConversationState, BindingPrincipal,
    BindingState, BindingWork, ProviderBinding,
};
use crate::sandbox::agent_io::{
    AgentActor, AgentAuthorizationRevision, AgentCommandEnvelope, AgentSourceKind,
    CommandLedgerError, CommandReservation,
};
use crate::sandbox::store::SandboxStoreError;
use cma_operation_runner::fenced_timeout::turn_binding_authority::{
    turn_binding_ancestry, turn_binding_check, turn_binding_context, turn_binding_source,
    BindingAncestry, BindingCheck,
    BindingCoordinates, BindingDecision, BindingPhase, BindingRoute, BindingSource,
};
use cma_sandbox_domain::command_parent::{BindingAdmission, BindingCommandIdentity};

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
    // formal: open — Provider and conversation model validation precede cma_operation_runner::fenced_timeout::turn_binding_authority::turn_binding_ancestry. The full model validators remain separate decisions.
    pub fn require_current(
        &self,
        binding: &ProviderBinding,
        conversation: &BindingConversation,
    ) -> Result<(), SandboxStoreError> {
        match turn_binding_check(BindingCheck::Provider(binding.validate())) {
            BindingDecision::CheckConversation => {}
            BindingDecision::Corrupt(error) => return Err(SandboxStoreError::Corrupt(error)),
            _ => unreachable!("only the provider was validated"),
        }
        match turn_binding_check(BindingCheck::Conversation(conversation.validate())) {
            BindingDecision::CompareRecords => {}
            BindingDecision::Corrupt(error) => return Err(SandboxStoreError::Corrupt(error)),
            _ => unreachable!("only the conversation was validated"),
        }
        let current = turn_binding_ancestry(
            BindingAncestry {
                provider: (binding, &self.binding),
                conversation: (conversation, &self.conversation),
                phase: match &binding.state {
                    BindingState::Ready => BindingPhase::Ready,
                    BindingState::Provisioning => BindingPhase::Provisioning,
                    BindingState::Failed { .. } => BindingPhase::Failed,
                    BindingState::Retired => BindingPhase::Retired,
                },
                delivering_credential: binding.work == BindingWork::DeliverCredential,
                conversation_ready: conversation.state == BindingConversationState::Ready,
                parent: BindingCoordinates {
                    binding: &binding.binding_id,
                    generation: binding.generation,
                    owner: binding.owner.as_str(),
                    sandbox: binding.sandbox_id.as_str(),
                    workspace: binding.workspace_id.as_str(),
                },
                child: BindingCoordinates {
                    binding: &conversation.binding_id,
                    generation: conversation.generation,
                    owner: conversation.owner.as_str(),
                    sandbox: conversation.sandbox_id.as_str(),
                    workspace: conversation.workspace_id.as_str(),
                },
            },
            |observed, retained| observed == retained,
            |observed, retained| observed == retained,
        );
        match turn_binding_check::<String>(BindingCheck::Current(current)) {
            BindingDecision::Current => Ok(()),
            BindingDecision::Conflict => Err(SandboxStoreError::Conflict),
            _ => unreachable!("both retained records were compared"),
        }
    }

    // formal: no decision — Supply the original event and actor to cma_operation_runner::fenced_timeout::turn_binding_authority::turn_binding_context and the resulting command fields to cma_operation_runner::fenced_timeout::turn_binding_authority::turn_binding_check.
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
        let event = envelope.command.external_event().map(|context| {
            (context.conversation_id.as_str(), context.provider_conversation_id.as_deref())
        });
        let api = match &envelope.actor {
            AgentActor::Api { subject, delegation_id } => {
                Some((subject.as_str(), delegation_id.as_deref()))
            }
            _ => None,
        };
        let (provider_conversation, api_actor_without_delegation) = turn_binding_context(event, api);
        let observed = BindingCommandIdentity {
            provider_conversation,
            authority_id: &envelope.authorization.authority_id,
            grant_revision: envelope.authorization.grant_revision,
            policy_revision: envelope.authorization.policy_revision,
            has_replay_principal: envelope.authorization.replay_principal.is_some(),
            agent_id: envelope.agent_id.as_str(),
            api_actor_without_delegation,
            api_source: envelope.source.kind == AgentSourceKind::Api,
        };
        match turn_binding_check::<String>(BindingCheck::Command(
            expected,
            observed,
            envelope.owner == self.binding.resource_owner(),
        )) {
            BindingDecision::Accepted => Ok(()),
            BindingDecision::Invalid => Err(CommandLedgerError::Invalid),
            _ => unreachable!("the command was just checked"),
        }
    }
}

impl CommandReservation {
    // formal: no decision — Supply the retained proof, authority and event to cma_operation_runner::fenced_timeout::turn_binding_authority::turn_binding_source.
    pub(crate) fn validate_binding(&self) -> Result<(), CommandLedgerError> {
        let route = turn_binding_source(BindingSource::Reservation {
            proof: self.binding.is_some(),
            authority: self.envelope.authorization.authority_id.as_bytes(),
            external_event: self.envelope.command.external_event().is_some(),
        });
        match route {
            BindingRoute::CheckProof => self
                .binding
                .as_ref()
                .expect("the reservation supplies a binding proof")
                .require_command(&self.envelope),
            BindingRoute::Invalid => Err(CommandLedgerError::Invalid),
            BindingRoute::Unbound => Ok(()),
            _ => unreachable!("the source is a reservation"),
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
