use super::*;
use cma_operation_runner::fenced_timeout::turn_binding_authority::{
    turn_binding_fence, turn_binding_first, turn_binding_read, turn_binding_source, BindingFence,
    BindingFenceStep, BindingRead, BindingReadStep, BindingRoute, BindingSlot, BindingSource,
};
use crate::sandbox::binding::store::{
    binding_has_work, conversation_has_work, conversation_storage_key, validate_binding_write,
    validate_conversation_write, validate_page_limit,
};
use crate::sandbox::binding::{
    BindingConversation, BindingConversationState, BindingState, BindingStore, BindingWork,
    ProviderBinding,
};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::AgentStatus;

#[async_trait]
impl BindingStore for InMemorySandboxStore {
    async fn conversation_reset_state(
        &self,
        binding: &str,
    ) -> Result<crate::sandbox::binding::ConversationResetState, SandboxStoreError> {
        let state = self.lock();
        let record = state
            .bindings
            .get(binding)
            .ok_or(SandboxStoreError::NotFound)?;
        let resets = state.binding_resets.get(binding);
        crate::sandbox::binding::ConversationResetState::validate_format(record, resets)
            .map_err(SandboxStoreError::Corrupt)?;
        Ok(resets.cloned().unwrap_or_default())
    }

    async fn reset_binding_conversation(
        &self,
        request: crate::sandbox::binding::ConversationResetRequest,
        enabled: bool,
    ) -> Result<
        crate::sandbox::binding::ConversationResetReceipt,
        crate::sandbox::binding::BindingError,
    > {
        super::binding_reset::apply(&mut self.lock(), request, enabled)
    }
    async fn contains_key_hash(&self, hash: &str) -> Result<bool, SandboxStoreError> {
        Ok(self.lock().binding_key_history.contains(hash))
    }
    async fn classify_worker_key_hash(&self, hash: &str) -> Result<bool, SandboxStoreError> {
        self.contains_key_hash(hash).await
    }
    async fn find_by_key_hash(
        &self,
        hash: &str,
    ) -> Result<Option<ProviderBinding>, SandboxStoreError> {
        Ok(self
            .lock()
            .bindings
            .values()
            .find(|value| {
                value.key_sha256 == hash
                    && value.state != crate::sandbox::binding::BindingState::Retired
            })
            .cloned())
    }
    async fn binding_conversation_for_agent(
        &self,
        binding: &str,
        generation: u64,
        agent: &crate::AgentId,
    ) -> Result<Option<BindingConversation>, SandboxStoreError> {
        Ok(self
            .lock()
            .binding_conversations
            .values()
            .find(|value| {
                value.binding_id == binding
                    && value.generation == generation
                    && value.agent_id == *agent
            })
            .cloned())
    }

    async fn binding(&self, id: &str) -> Result<Option<ProviderBinding>, SandboxStoreError> {
        Ok(self.lock().bindings.get(id).cloned())
    }

    async fn save_binding(
        &self,
        expected: Option<u64>,
        next: ProviderBinding,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        validate_binding_write(state.bindings.get(&next.binding_id), expected, &next)?;
        if next.existing_agent.is_none()
            && state
                .bindings
                .get(&next.binding_id)
                .is_none_or(|old| old.generation != next.generation)
        {
            super::admission::require_operator_open(
                &state,
                crate::admission::AdmissionCause::Fresh,
            )?;
        }
        if state
            .bindings
            .values()
            .any(|value| value.binding_id != next.binding_id && value.key_sha256 == next.key_sha256)
        {
            return Err(SandboxStoreError::Conflict);
        }
        state.binding_key_history.insert(next.key_sha256.clone());
        state.bindings.insert(next.binding_id.clone(), next);
        Ok(())
    }

    async fn pending_bindings(
        &self,
        after: Option<&str>,
        limit: u16,
    ) -> Result<Vec<ProviderBinding>, SandboxStoreError> {
        validate_page_limit(limit)?;
        Ok(self
            .lock()
            .bindings
            .values()
            .filter(|b| {
                (binding_has_work(b)
                    || crate::sandbox::binding::store::binding_is_recovery_candidate(b))
                    && after.is_none_or(|after| b.binding_id.as_str() > after)
            })
            .take(usize::from(limit))
            .cloned()
            .collect())
    }

    async fn binding_conversation(
        &self,
        binding: &str,
        generation: u64,
        id: &str,
    ) -> Result<Option<BindingConversation>, SandboxStoreError> {
        Ok(self
            .lock()
            .binding_conversations
            .get(&format!("{binding}:{generation:020}:{id}"))
            .cloned())
    }

    async fn save_binding_conversation(
        &self,
        binding_revision: u64,
        expected: Option<u64>,
        next: BindingConversation,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let binding = state
            .bindings
            .get(&next.binding_id)
            .ok_or(SandboxStoreError::NotFound)?;
        let key = conversation_storage_key(&next);
        validate_conversation_write(
            binding,
            binding_revision,
            state.binding_conversations.get(&key),
            expected,
            &next,
        )?;
        if expected.is_none()
            && !state.binding_conversations.contains_key(&key)
            && matches!(
                next.state,
                crate::sandbox::binding::BindingConversationState::Provisioning
                    | crate::sandbox::binding::BindingConversationState::Ready
            )
        {
            super::admission::require_operator_open(
                &state,
                crate::admission::AdmissionCause::Fresh,
            )?;
        }
        if state.binding_conversations.iter().any(|(id, value)| {
            id != &key
                && value.agent_id == next.agent_id
                && value.binding_id == next.binding_id
                && value.generation == next.generation
        }) {
            return Err(SandboxStoreError::Conflict);
        }
        state
            .binding_association_index
            .insert((next.owner.clone(), next.agent_id.clone(), key.clone()), ());
        state.binding_conversations.insert(key, next);
        Ok(())
    }

    async fn binding_conversations(
        &self,
        binding: &str,
        generation: u64,
        after: Option<&str>,
        limit: u16,
    ) -> Result<Vec<BindingConversation>, SandboxStoreError> {
        validate_page_limit(limit)?;
        Ok(self
            .lock()
            .binding_conversations
            .values()
            .filter(|c| {
                c.binding_id == binding
                    && c.generation == generation
                    && after.is_none_or(|after| c.conversation_id.as_str() > after)
            })
            .take(usize::from(limit))
            .cloned()
            .collect())
    }

    async fn pending_binding_conversations(
        &self,
        after: Option<&str>,
        limit: u16,
    ) -> Result<Vec<BindingConversation>, SandboxStoreError> {
        validate_page_limit(limit)?;
        Ok(self
            .lock()
            .binding_conversations
            .iter()
            .filter(|(key, c)| {
                conversation_has_work(c) && after.is_none_or(|after| key.as_str() > after)
            })
            .take(usize::from(limit))
            .map(|(_, c)| c.clone())
            .collect())
    }
}

/// Stage local route retirement in the same candidate as the Agent tombstone.
pub(super) fn retire_workspace_delete_bindings(
    state: &mut State,
    agent: &Agent,
    lease: &ActiveOpLease,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let current = state
        .agents
        .get(&agent.id)
        .ok_or(SandboxStoreError::NotFound)?;
    if lease.op_kind != MajorOpKind::DeleteAgent
        || lease.phase != OpExecPhase::Executing
        || lease.op_id.is_empty()
        || lease.op_fence == 0
        || current.operation_lease() != Some(lease)
        || agent.operation_lease() != Some(lease)
        || current.operation_fence() != lease.op_fence
        || agent.operation_fence() != lease.op_fence
        || current.status != AgentStatus::Deleting
        || agent.status != AgentStatus::Deleting
        || current.id != agent.id
        || current.revision != agent.revision
        || current.owner != agent.owner
        || current.sandbox_id != agent.sandbox_id
        || current.workspace_id != agent.workspace_id
        || current.worktree_id != agent.worktree_id
        || crate::seconds_from_rfc3339(at).is_none()
    {
        return Err(SandboxStoreError::Conflict);
    }

    let mut conversations = Vec::new();
    for (key, conversation) in state.binding_conversations.iter().filter(|(_, record)| {
        record.agent_id == agent.id
            && record.worktree_id == agent.worktree_id
            && record.owner == agent.owner
            && record.sandbox_id == agent.sandbox_id
            && record.workspace_id == agent.workspace_id
            && !matches!(
                record.state,
                BindingConversationState::Retiring | BindingConversationState::Retired
            )
    }) {
        let binding = state
            .bindings
            .get(&conversation.binding_id)
            .ok_or_else(|| {
                SandboxStoreError::Corrupt("binding conversation is missing its binding".into())
            })?;
        let mut next = conversation.clone();
        next.state = BindingConversationState::Retiring;
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        next.updated_at = at.max(conversation.updated_at.as_str()).to_owned();
        validate_conversation_write(
            binding,
            binding.revision,
            Some(conversation),
            Some(conversation.revision),
            &next,
        )?;
        conversations.push((key.clone(), next));
    }

    let mut bindings = Vec::new();
    for (id, binding) in state.bindings.iter().filter(|(_, record)| {
        record.owner == agent.owner
            && record.sandbox_id == agent.sandbox_id
            && record.workspace_id == agent.workspace_id
            && record.state != BindingState::Retired
            && record.existing_agent.as_ref().is_some_and(|target| {
                target.agent_id == agent.id && target.worktree_id == agent.worktree_id
            })
    }) {
        let mut next = binding.clone();
        next.state = BindingState::Retired;
        next.work = BindingWork::RetireCurrentConversations;
        next.advance_revision(at.max(binding.updated_at.as_str()).to_owned())
            .map_err(SandboxStoreError::Corrupt)?;
        validate_binding_write(Some(binding), Some(binding.revision), &next)?;
        bindings.push((id.clone(), next));
    }

    state.binding_conversations.extend(conversations);
    state.bindings.extend(bindings);
    Ok(())
}

// formal: no decision — Observe the exact locked binding and conversation in the order selected by cma_operation_runner::fenced_timeout::turn_binding_authority::turn_binding_fence.
pub(super) fn require_conversation_authority(
    state: &super::State,
    proof: Option<&crate::sandbox::binding::BindingConversationAuthority>,
) -> Result<(), SandboxStoreError> {
    let route = turn_binding_fence(BindingFence::Proof { supplied: proof.is_some() });
    if route == BindingFenceStep::Skip {
        return Ok(());
    }
    let proof = proof.expect("a binding proof is present");
    let binding = state.bindings.get(&proof.binding.binding_id);
    if turn_binding_fence(BindingFence::Provider { found: binding.is_some() })
        != BindingFenceStep::ReadConversation
    {
        return Err(SandboxStoreError::Conflict);
    }
    let conversation = state.binding_conversations.get(&conversation_storage_key(&proof.conversation));
    if turn_binding_fence(BindingFence::Conversation { found: conversation.is_some() })
        != BindingFenceStep::Validate
    {
        return Err(SandboxStoreError::Conflict);
    }
    proof.require_current(
        binding.expect("the retained binding was read"),
        conversation.expect("the retained conversation was read"),
    )
}

// formal: no decision — Supply the active binding and ordered stored keys to cma_operation_runner::fenced_timeout::turn_binding_authority::turn_binding_first and turn_binding_read.
pub(super) fn continuation_retry_authority(
    state: &super::State,
    envelope: &crate::sandbox::agent_io::AgentCommandEnvelope,
) -> bool {
    let authority = &envelope.authorization.authority_id;
    let BindingRoute::ReadBinding(offset) =
        turn_binding_source(BindingSource::Retry(authority.as_bytes()))
    else {
        return false;
    };
    let id = &authority[offset..];
    let BindingReadStep::ReadConversation(binding) = turn_binding_read::<_, ()>(
        BindingRead::Provider(Ok(state.bindings.get(id))),
    ) else {
        return false;
    };
    let rows = state.binding_conversations.values().collect::<Vec<_>>();
    let keys = rows
        .iter()
        .map(|row| BindingSlot {
            binding: &row.binding_id,
            generation: row.generation,
            agent: row.agent_id.as_str(),
        })
        .collect::<Vec<_>>();
    let selected = turn_binding_first(
        BindingSlot {
            binding: id,
            generation: binding.generation,
            agent: envelope.agent_id.as_str(),
        },
        &keys,
    );
    let BindingReadStep::CheckCommand(conversation) = turn_binding_read::<_, ()>(
        BindingRead::Conversation(Ok(selected.map(|index| rows[index]))),
    ) else {
        return false;
    };
    let proof = crate::sandbox::binding::BindingConversationAuthority {
        binding: binding.clone(),
        conversation: conversation.clone(),
    };
    let checked = proof.require_command(envelope);
    matches!(turn_binding_read(BindingRead::Proof(proof, checked)), BindingReadStep::Retry(_))
}
