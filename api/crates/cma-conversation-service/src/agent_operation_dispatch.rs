use layer2_core::sandbox::{
    AgentRuntimeInput as ConversationInput,
    AgentRuntimeContentBlock as ContentBlock,
    AgentRuntimePermissionDecision as PermissionDecision,
    AgentRuntimePermissionLocator as PermissionLocator,
    AgentRuntimePromptIdentity as PromptIdentity,
};
pub(super) use layer2_core::sandbox::{new_operation, operation_log};
use layer2_core::sandbox::agent_io::InterruptTiming;

use layer2_core::{now_rfc3339, RuntimeCapability};
use crate::operation_admission::rules::{
    agent_message_valid, approval_requires_credit, approval_runtime_value, claimed_message_effect, interrupt_status,
    no_recorded_turn, pending_approval,
    positive_active_turn, queue_admission, recover_runtime_attachment, runtime_coordinates,
    ApprovalEntry, AttachmentRefusal, MissingRuntime, QueueAdmission,
};
use crate::operation_commit::rules::operation_last_sequence;

use super::agent_operation_service::operation_store_error;
use layer2_core::sandbox::store::{AgentConversationStore, SandboxMutationGuard};
use super::{
    Agent, AgentLogKind, AgentMessageOutcome, AgentOperationError, AgentOperationIntent,
    AgentOperationService, AgentRuntimeTarget, AgentStatus, QueuedAgentMessage,
    MAX_AGENT_MESSAGE_BYTES, MAX_QUEUED_AGENT_MESSAGES,
};

#[derive(Clone)]
pub(super) struct ApprovalSnapshot {
    pub(super) approval_id: String,
    pub(super) action: Option<String>,
    pub(super) detail: Option<String>,
    pub(super) runtime_locator: Option<String>,
}

#[derive(Clone)]
pub(super) enum PreWriteRollback {
    Settings(Option<super::AgentSettings>),
    NewTurn,
    Approval(ApprovalSnapshot),
    WaitingApproval,
    None,
}

pub(super) struct PreparedAgentOperation {
    pub(super) target: AgentRuntimeTarget,
    pub(super) operation_sequence: u64,
    pub(super) turn_sequence: u64,
    pub(super) required: Vec<RuntimeCapability>,
    pub(super) input: ConversationInput,
    pub(super) rollback: PreWriteRollback,
    pub(super) queued_message_sequence: Option<u64>,
}

impl AgentOperationService {
    // formal: core — Enforce the UTF-8 byte limit and require message content. | operation_admission::rules::agent_message_valid
    pub(super) fn validate_message(&self, text: &str) -> Result<(), AgentOperationError> {
        if !agent_message_valid(text, MAX_AGENT_MESSAGE_BYTES) {
            return Err(AgentOperationError::InvalidRequest(format!(
                "message must contain between 1 and {MAX_AGENT_MESSAGE_BYTES} bytes"
            )));
        }
        Ok(())
    }

    pub(super) fn validate_approval_id(
        &self,
        approval_id: &str,
    ) -> Result<(), AgentOperationError> {
        cma_sandbox_domain::agent_operation::admission::admit_operation_approval(
            approval_id.to_owned(),
            super::AgentApprovalDecision::Deny,
        )
        .map(|_| ())
        .map_err(|error| AgentOperationError::InvalidRequest(error.to_string()))
    }

    // formal: core — Refuse an admitted claim before checking queue room, then retain the exact new sequence. | operation_admission::rules::queue_admission
    pub(super) async fn queue_message(
        &self,
        current: Agent,
        text: String,
        parent: SandboxMutationGuard,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        match queue_admission(
            self.command_claim.as_ref(),
            current.conversation.queued_messages.len(),
            MAX_QUEUED_AGENT_MESSAGES,
        ) {
            QueueAdmission::RefuseClaim => {
                return Err(AgentOperationError::StatusConflict { status: current.status });
            }
            QueueAdmission::Full(limit) => {
                return Err(AgentOperationError::QueueCapacityExceeded { limit });
            }
            QueueAdmission::Admit => {}
        }
        let at = now_rfc3339();
        let sequence = next_sequence(current.conversation.last_seq)?;
        let message = QueuedAgentMessage::new(sequence, text.clone(), at.clone())
            .map_err(|error| AgentOperationError::InvalidRequest(error.to_string()))?;
        let mut next = current.clone();
        next.conversation.queued_messages.push(message);
        let mut logs = vec![AgentLogKind::OwnerMessage {
            content: text.clone(),
        }];
        logs.extend(
            next.conversation
                .observations
                .metadata
                .record_task_preview(&text),
        );
        let agent = self
            .commit_admission(&current, next, logs, at, parent)
            .await?
            .0;
        Ok(AgentMessageOutcome::Queued { agent, sequence })
    }

    // formal: core — Bind each task or Trigger effect to the original captured command claim. | operation_admission::rules::claimed_message_effect
    pub(super) async fn fence_message(
        &self,
        current: Agent,
        text: String,
        parent: SandboxMutationGuard,
        metadata: std::collections::BTreeMap<String, String>,
        task_acceptance: Option<&layer2_core::sandbox::task_acceptance::TaskAcceptanceIntent>,
    ) -> Result<PreparedAgentOperation, AgentOperationError> {
        self.check_model_funding(&current).await?;
        if !no_recorded_turn(current.conversation.active_turn) {
            return Err(AgentOperationError::Corrupt(
                "ready agent already has an active turn".into(),
            ));
        }
        let target = runtime_target(&current)?;
        let required = vec![RuntimeCapability::Conversation];
        self.require_runtime(&target, &required).await?;
        let at = now_rfc3339();
        let operation_sequence = next_sequence(current.conversation.last_seq)?;
        let turn_sequence = operation_last_sequence(operation_sequence, 1)
            .ok_or_else(|| AgentOperationError::Corrupt("agent turn sequence overflow".into()))?;
        let intent = AgentOperationIntent::send_message(&text);
        let mut next = current.clone();
        next.conversation.operation = Some(new_operation(
            operation_sequence,
            &target,
            turn_sequence,
            intent,
            &at,
        )?);
        next.conversation.active_turn = Some(turn_sequence);
        if let Some((intent, claim)) =
            claimed_message_effect(task_acceptance, self.command_claim.as_ref())
                .map_err(|()| AgentOperationError::Conflict)?
        {
            let acceptance = &mut next.conversation.observations.task_acceptance;
            *acceptance = Some(layer2_core::sandbox::task_acceptance::TaskAcceptance::bind(
                acceptance.as_ref(),
                intent,
                &claim.command_id,
                turn_sequence,
            )?);
        }
        next.transition(AgentStatus::Working, at.clone(), None)
            .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        let mut logs = vec![
            operation_log(&next, operation_sequence)?,
            AgentLogKind::TurnStarted {
                model: Some(current.settings().model),
                turn_sequence,
                origin_key: self
                    .command_claim
                    .as_ref()
                    .map(|claim| format!("command:{}", claim.command_id.as_str())),
            },
            AgentLogKind::OwnerMessage {
                content: text.clone(),
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Ready,
                to: AgentStatus::Working,
            },
        ];
        if !metadata.is_empty() {
            logs.push(AgentLogKind::TurnMetadataSet {
                turn_sequence,
                metadata,
            });
        }
        let onboarding_setup = self
            .trigger_authority
            .as_ref()
            .is_some_and(|authority| authority.fence().binding().is_onboarding_setup());
        if !onboarding_setup {
            logs.extend(
                next.conversation
                    .observations
                    .metadata
                    .record_task_preview(&text),
            );
        }
        if let Some((authority, claim)) =
            claimed_message_effect(self.trigger_authority.as_ref(), self.command_claim.as_ref())
                .map_err(|()| AgentOperationError::Conflict)?
        {
            super::agent_io::trigger::fence_first(
                authority,
                &current,
                &mut next,
                claim.fence,
                &at,
                &mut logs,
            )?;
        }
        self.commit_admission(&current, next, logs, at, parent)
            .await?;
        let prompt_id = PromptIdentity::new(
            &target.conversation_id,
            target.runtime_generation,
            turn_sequence,
        );
        Ok(PreparedAgentOperation {
            target,
            operation_sequence,
            turn_sequence,
            required,
            input: ConversationInput::RecoverablePrompt {
                content: vec![ContentBlock::from(text)],
                prompt_id,
            },
            rollback: PreWriteRollback::NewTurn,
            queued_message_sequence: None,
        })
    }

    // formal: core — Keep the original positive active turn and fence a new operation on that turn. | operation_admission::rules::positive_active_turn
    pub(super) async fn fence_steer(
        &self,
        current: Agent,
        text: String,
        parent: SandboxMutationGuard,
    ) -> Result<PreparedAgentOperation, AgentOperationError> {
        self.require_model_credit()?;
        let turn_sequence = active_turn(&current)?;
        let target = runtime_target(&current)?;
        let required = vec![RuntimeCapability::Conversation, RuntimeCapability::Steer];
        self.require_runtime(&target, &required).await?;
        let at = now_rfc3339();
        let operation_sequence = next_sequence(current.conversation.last_seq)?;
        let mut next = current.clone();
        next.conversation.operation = Some(new_operation(
            operation_sequence,
            &target,
            turn_sequence,
            AgentOperationIntent::steer(&text),
            &at,
        )?);
        let logs = vec![
            operation_log(&next, operation_sequence)?,
            AgentLogKind::OwnerMessage {
                content: text.clone(),
            },
        ];
        self.commit_admission(&current, next, logs, at, parent)
            .await?;
        Ok(PreparedAgentOperation {
            target,
            operation_sequence,
            turn_sequence,
            required,
            input: ConversationInput::Steer(vec![ContentBlock::from(text)]),
            rollback: PreWriteRollback::None,
            queued_message_sequence: None,
        })
    }

    // formal: core — Bind the Interrupt to the positive active turn and use the original status to select its rollback. | operation_admission::rules::interrupt_status
    pub(super) async fn fence_interrupt(
        &self,
        current: Agent,
        parent: SandboxMutationGuard,
        timing: &mut InterruptTiming<'_>,
    ) -> Result<PreparedAgentOperation, AgentOperationError> {
        let turn_sequence = active_turn(&current)?;
        let target = runtime_target(&current)?;
        let required = vec![
            RuntimeCapability::Conversation,
            RuntimeCapability::Interrupt,
        ];
        let lookup = self.require_runtime(&target, &required);
        timing.lookup(lookup).await?;
        let at = now_rfc3339();
        let operation_sequence = next_sequence(current.conversation.last_seq)?;
        let mut next = current.clone();
        next.conversation.operation = Some(new_operation(
            operation_sequence,
            &target,
            turn_sequence,
            AgentOperationIntent::Interrupt,
            &at,
        )?);
        let mut logs = vec![operation_log(&next, operation_sequence)?];
        let rollback = if let Some(status) = interrupt_status(current.status) {
            next.transition(status, at.clone(), None)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
            logs.push(AgentLogKind::StatusChanged {
                from: current.status,
                to: status,
            });
            PreWriteRollback::WaitingApproval
        } else {
            PreWriteRollback::None
        };
        let commit = self.commit_admission(&current, next, logs, at, parent);
        let (_, committed) = timing.bind(commit).await?;
        Ok(PreparedAgentOperation {
            target,
            operation_sequence: committed
                .first()
                .ok_or_else(|| {
                    AgentOperationError::Corrupt("interrupt fence receipt is empty".into())
                })?
                .seq,
            turn_sequence,
            required,
            input: ConversationInput::Cancel,
            rollback,
            queued_message_sequence: None,
        })
    }

    // formal: core — Check credit for the selected decision, then retain the first exact pending approval. | operation_admission::rules::pending_approval
    pub(super) async fn fence_approval(
        &self,
        current: Agent,
        approval_id: String,
        decision: super::AgentApprovalDecision,
        parent: SandboxMutationGuard,
    ) -> Result<PreparedAgentOperation, AgentOperationError> {
        if approval_requires_credit(decision) {
            self.require_model_credit()?;
        }
        let turn_sequence = active_turn(&current)?;
        let pending =
            AgentConversationStore::pending_agent_approvals(self.store.as_ref(), &current.id)
                .await
                .map_err(operation_store_error)?;
        let entries: Vec<_> = pending
            .iter()
            .map(|entry| match &entry.kind {
                AgentLogKind::ApprovalRequested {
                    approval_id,
                    action,
                    detail,
                    runtime_locator,
                } => Some(ApprovalEntry {
                    id: approval_id,
                    action: action.as_deref(),
                    detail: detail.as_deref(),
                    locator: runtime_locator.as_deref(),
                }),
                _ => None,
            })
            .collect();
        let (entry, approvals_remain) = pending_approval(&approval_id, &entries)
            .ok_or_else(|| AgentOperationError::ApprovalNotPending {
                approval_id: approval_id.clone(),
            })?;
        let snapshot = ApprovalSnapshot {
            approval_id: entry.id.to_owned(),
            action: entry.action.map(str::to_owned),
            detail: entry.detail.map(str::to_owned),
            runtime_locator: entry.locator.map(str::to_owned),
        };
        let target = runtime_target(&current)?;
        let required = vec![RuntimeCapability::Conversation];
        self.require_runtime(&target, &required).await?;
        let at = now_rfc3339();
        let operation_sequence = next_sequence(current.conversation.last_seq)?;
        let intent = AgentOperationIntent::answer_approval(approval_id.clone(), decision)
            .map_err(|error| AgentOperationError::InvalidRequest(error.to_string()))?;
        let mut next = current.clone();
        next.conversation.operation = Some(new_operation(
            operation_sequence,
            &target,
            turn_sequence,
            intent,
            &at,
        )?);
        let mut logs = vec![
            operation_log(&next, operation_sequence)?,
            AgentLogKind::ApprovalResolved {
                approval_id: approval_id.clone(),
                decision: decision.as_str().into(),
            },
        ];
        if !approvals_remain {
            next.transition(AgentStatus::Working, at.clone(), None)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
            logs.push(AgentLogKind::StatusChanged {
                from: AgentStatus::WaitingApproval,
                to: AgentStatus::Working,
            });
        }
        self.commit_admission(&current, next, logs, at, parent)
            .await?;
        let locator = snapshot
            .runtime_locator
            .as_ref()
            .map(|value| PermissionLocator::new(value.clone()));
        Ok(PreparedAgentOperation {
            target,
            operation_sequence,
            turn_sequence,
            required,
            input: ConversationInput::PermissionAnswer {
                id: approval_id,
                locator,
                decision: runtime_decision(decision),
            },
            rollback: PreWriteRollback::Approval(snapshot),
            queued_message_sequence: None,
        })
    }

    // formal: core — Recover only the original claimed command's missing or stale attachment. | operation_admission::rules::recover_runtime_attachment
    pub(super) async fn require_runtime(
        &self,
        target: &AgentRuntimeTarget,
        required: &[RuntimeCapability],
    ) -> Result<(), AgentOperationError> {
        let connection = match self.runtimes.resolve(target).await {
            Ok(connection) => connection,
            Err(error) => {
                let refusal = match &error {
                    super::AgentRuntimeError::NotFound => AttachmentRefusal::Missing,
                    super::AgentRuntimeError::StaleGeneration => AttachmentRefusal::StaleGeneration,
                    super::AgentRuntimeError::Unavailable(_) => AttachmentRefusal::Unavailable,
                };
                if recover_runtime_attachment(self.command_claim.as_ref(), refusal) {
                    self.runtimes.recover_missing_attachment(target).await;
                    return Err(AgentOperationError::RuntimeAttachmentUnavailable(error));
                }
                return Err(AgentOperationError::RuntimeUnavailable(error.to_string()));
            }
        };
        connection
            .capabilities
            .require(required.iter().copied())
            .map_err(|capability| AgentOperationError::CapabilityUnsupported { capability })
    }
}

// formal: core — Retain the exact runtime target or its original missing-field error. | operation_admission::rules::runtime_coordinates
pub(super) fn runtime_target(agent: &Agent) -> Result<AgentRuntimeTarget, AgentOperationError> {
    match runtime_coordinates(
        agent.conversation.conversation_id.as_deref(),
        agent.conversation.runtime_generation,
    ) {
        Ok((conversation_id, runtime_generation)) => Ok(AgentRuntimeTarget {
            agent_id: agent.id.clone(),
            conversation_id: conversation_id.to_owned(),
            runtime_generation,
        }),
        Err(MissingRuntime::Conversation) => {
            Err(AgentOperationError::Corrupt("conversation identity is absent".into()))
        }
        Err(MissingRuntime::Generation) => {
            Err(AgentOperationError::Corrupt("runtime generation is absent".into()))
        }
    }
}

// formal: core — Return the original positive active turn or the existing missing-turn error. | operation_admission::rules::positive_active_turn
fn active_turn(agent: &Agent) -> Result<u64, AgentOperationError> {
    positive_active_turn(agent.conversation.active_turn).ok_or(AgentOperationError::NoActiveTurn)
}

// formal: core — Advance exactly one sequence position and preserve the original overflow refusal. | operation_commit::rules::operation_last_sequence
pub(super) fn next_sequence(current: u64) -> Result<u64, AgentOperationError> {
    operation_last_sequence(current, 1)
        .ok_or_else(|| AgentOperationError::Corrupt("agent sequence overflow".into()))
}

// formal: core — Project the original approval to its exact runtime value. | operation_admission::rules::approval_runtime_value
fn runtime_decision(decision: super::AgentApprovalDecision) -> PermissionDecision {
    approval_runtime_value(
        decision,
        PermissionDecision::Allow,
        PermissionDecision::Deny,
        PermissionDecision::Abort,
    )
}
