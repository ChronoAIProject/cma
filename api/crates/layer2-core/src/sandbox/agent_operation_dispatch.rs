use std::sync::Arc;

use cma_operation_runner::fenced_timeout::turn_delivery_rules::turn_interrupt_resumes;
use cma_operation_runner::fenced_timeout::turn_rules::{turn_answer, ApprovalAnswer};
use layer3_adapter::{
    prompt_permission::PromptAttempt, ContentBlock, ConversationInput, PermissionDecision,
    PermissionLocator,
};

use crate::{now_rfc3339, RuntimeCapability};

use super::agent_operation_service::operation_store_error;
use super::prompt_start_rules::{may_confirm, unbegun_prompt, ConfirmingOwner, UnbegunPrompt};
use super::store::{AgentConversationStore, SandboxMutationGuard};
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
    pub(super) fn validate_message(&self, text: &str) -> Result<(), AgentOperationError> {
        if text.trim().is_empty() || text.len() > MAX_AGENT_MESSAGE_BYTES {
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
        super::AgentOperationIntent::answer_approval(
            approval_id.to_owned(),
            super::AgentApprovalDecision::Deny,
        )
        .map(|_| ())
        .map_err(|error| AgentOperationError::InvalidRequest(error.to_string()))
    }

    pub(super) async fn queue_message(
        &self,
        current: Agent,
        text: String,
        parent: SandboxMutationGuard,
    ) -> Result<AgentMessageOutcome, AgentOperationError> {
        if self.command_claim.is_some() {
            return Err(AgentOperationError::StatusConflict {
                status: current.status,
            });
        }
        if current.conversation.queued_messages.len() >= MAX_QUEUED_AGENT_MESSAGES {
            return Err(AgentOperationError::QueueCapacityExceeded {
                limit: MAX_QUEUED_AGENT_MESSAGES,
            });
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

    pub(super) async fn fence_message(
        &self,
        current: Agent,
        text: String,
        parent: SandboxMutationGuard,
        metadata: std::collections::BTreeMap<String, String>,
        task_acceptance: Option<&super::task_acceptance::TaskAcceptanceIntent>,
    ) -> Result<PreparedAgentOperation, AgentOperationError> {
        self.check_model_funding(&current).await?;
        if current.conversation.active_turn.is_some() {
            return Err(AgentOperationError::Corrupt(
                "ready agent already has an active turn".into(),
            ));
        }
        let target = runtime_target(&current)?;
        let required = vec![RuntimeCapability::Conversation];
        let input = self.require_runtime(&target, &required).await?;
        self.require_permission(&target, input).await?;
        let at = now_rfc3339();
        let operation_sequence = next_sequence(current.conversation.last_seq)?;
        let turn_sequence = operation_sequence
            .checked_add(1)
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
        if let Some(intent) = task_acceptance {
            let claim = self
                .command_claim
                .as_ref()
                .ok_or(AgentOperationError::Conflict)?;
            let acceptance = &mut next.conversation.observations.task_acceptance;
            *acceptance = Some(super::task_acceptance::TaskAcceptance::bind(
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
        if let Some(authority) = &self.trigger_authority {
            super::agent_io::trigger::fence_first(
                authority,
                &current,
                &mut next,
                self.command_claim
                    .as_ref()
                    .ok_or(AgentOperationError::Conflict)?
                    .fence,
                &at,
                &mut logs,
            )?;
        }
        self.commit_admission(&current, next, logs, at, parent)
            .await?;
        let prompt_id = layer3_adapter::PromptIdentity::new(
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

    pub(super) async fn fence_interrupt(
        &self,
        current: Agent,
        parent: SandboxMutationGuard,
        timing: &mut super::agent_io::InterruptTiming<'_>,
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
        let was_waiting = turn_interrupt_resumes(current.status);
        let mut next = current.clone();
        next.conversation.operation = Some(new_operation(
            operation_sequence,
            &target,
            turn_sequence,
            AgentOperationIntent::Interrupt,
            &at,
        )?);
        let mut logs = vec![operation_log(&next, operation_sequence)?];
        if was_waiting {
            next.transition(AgentStatus::Working, at.clone(), None)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
            logs.push(AgentLogKind::StatusChanged {
                from: AgentStatus::WaitingApproval,
                to: AgentStatus::Working,
            });
        }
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
            rollback: if was_waiting {
                PreWriteRollback::WaitingApproval
            } else {
                PreWriteRollback::None
            },
            queued_message_sequence: None,
        })
    }

    pub(super) async fn fence_approval(
        &self,
        current: Agent,
        approval_id: String,
        decision: super::AgentApprovalDecision,
        parent: SandboxMutationGuard,
    ) -> Result<PreparedAgentOperation, AgentOperationError> {
        if decision != super::AgentApprovalDecision::Abort {
            self.require_model_credit()?;
        }
        let turn_sequence = active_turn(&current)?;
        let pending =
            AgentConversationStore::pending_agent_approvals(self.store.as_ref(), &current.id)
                .await
                .map_err(operation_store_error)?;
        let ids: Vec<_> = pending
            .iter()
            .map(|entry| match &entry.kind {
                AgentLogKind::ApprovalRequested { approval_id, .. } => Some(approval_id.as_str()),
                _ => None,
            })
            .collect();
        let (index, approvals_remain) = match turn_answer(&ids, &approval_id) {
            ApprovalAnswer::Missing => {
                return Err(AgentOperationError::ApprovalNotPending { approval_id })
            }
            ApprovalAnswer::KeepWaiting(index) => (index, true),
            ApprovalAnswer::Resume(index) => (index, false),
        };
        let Some(AgentLogKind::ApprovalRequested {
            approval_id: found,
            action,
            detail,
            runtime_locator,
        }) = pending.into_iter().nth(index).map(|entry| entry.kind)
        else {
            return Err(AgentOperationError::Corrupt(
                "approval selection changed".into(),
            ));
        };
        let snapshot = ApprovalSnapshot {
            approval_id: found,
            action,
            detail,
            runtime_locator,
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

    // formal: blocked — Resolve the original attachment and recover only a claimed missing or stale connection. | Async registry and recovery ports | turn_execution selects attachment recovery before the original error. | sandbox::agent_operation_tests::command_driver_tests::retries::pending_attachment_releases_claim_waits_and_dispatches_original_or_expires
    pub(super) async fn require_runtime(
        &self,
        target: &AgentRuntimeTarget,
        required: &[RuntimeCapability],
    ) -> Result<layer3_adapter::ConversationInputSender, AgentOperationError> {
        let connection = match self.runtimes.resolve(target).await {
            Ok(connection) => connection,
            Err(error) => {
                use cma_operation_runner::fenced_timeout::turn_rules::{
                    turn_execution, AttachmentReply, TurnExecution, TurnExecutionStep,
                };
                let reply = match &error {
                    super::AgentRuntimeError::NotFound => AttachmentReply::NotFound,
                    super::AgentRuntimeError::StaleGeneration => AttachmentReply::StaleGeneration,
                    super::AgentRuntimeError::Unavailable(_) => AttachmentReply::Unavailable,
                };
                let check = TurnExecution::Attachment {
                    claimed: self.command_claim.is_some(),
                    reply,
                };
                if turn_execution(check) == TurnExecutionStep::RecoverAttachment {
                    self.runtimes.recover_missing_attachment(target).await;
                    return Err(AgentOperationError::RuntimeAttachmentUnavailable(error));
                }
                return Err(AgentOperationError::RuntimeUnavailable(error.to_string()));
            }
        };
        connection
            .capabilities
            .require(required.iter().copied())
            .map_err(|capability| AgentOperationError::CapabilityUnsupported { capability })?;
        Ok(connection.input)
    }

    /// Confirm the attachment's permission before the message is recorded. A
    /// claimed command keeps its place in the queue and is tried again.
    // formal: core — Keep an unconfirmed prompt out of the durable record. | sandbox::prompt_start_rules::unbegun_prompt
    async fn require_permission(
        &self,
        target: &AgentRuntimeTarget,
        input: layer3_adapter::ConversationInputSender,
    ) -> Result<(), AgentOperationError> {
        let guard = PermissionInputGuard {
            runtimes: self.runtimes.clone(),
            target: target.clone(),
            input: input.clone(),
            owner: crate::agent_ownership::execution_authority(),
        };
        if input.confirm_permission(Arc::new(guard)).await == PromptAttempt::Begin {
            return Ok(());
        }
        match unbegun_prompt(self.command_claim.is_some()) {
            UnbegunPrompt::StaysQueued => {
                self.runtimes.recover_missing_attachment(target).await;
                Err(AgentOperationError::RuntimeAttachmentUnavailable(
                    super::AgentRuntimeError::NotFound,
                ))
            }
            UnbegunPrompt::Refused => Err(AgentOperationError::RuntimeUnavailable(
                "the Agent permission could not be confirmed".into(),
            )),
        }
    }
}

/// Binds the permission to the attachment that was resolved for this message
/// and to the owner that resolved it, until the write itself.
struct PermissionInputGuard {
    runtimes: Arc<dyn super::AgentRuntimeRegistry>,
    target: AgentRuntimeTarget,
    input: layer3_adapter::ConversationInputSender,
    owner: Option<Arc<crate::agent_ownership::Authority>>,
}

#[async_trait::async_trait]
impl layer3_adapter::ConversationInputGuard for PermissionInputGuard {
    // formal: core — Observe the attachment and its owner at the write. | sandbox::prompt_start_rules::may_confirm
    async fn check(&self) -> layer3_adapter::Result<()> {
        let same_attachment = self
            .runtimes
            .resolve(&self.target)
            .await
            .is_ok_and(|current| current.input.same_channel(&self.input));
        let agent = self.target.agent_id.as_str();
        // The rule refuses another Agent's owner by its name alone, so that
        // ownership is not observed here.
        let owner = self.owner.as_ref().map(|owner| {
            let named = owner.token.agent_id.as_str();
            ConfirmingOwner {
                agent: named,
                live: named == agent && owner.is_current(),
            }
        });
        if may_confirm(owner, agent, same_attachment) {
            Ok(())
        } else {
            Err(layer3_adapter::AdapterError::Rejected(
                "the Agent attachment is no longer current".into(),
            ))
        }
    }
}

// formal: open — Accept the original nonblank conversation before requiring a positive runtime generation. | cma_operation_runner::fenced_timeout::turn_rules::turn_execution
pub(super) fn runtime_target(agent: &Agent) -> Result<AgentRuntimeTarget, AgentOperationError> {
    use cma_operation_runner::fenced_timeout::turn_rules::{
        turn_execution, RuntimeConversation, TurnExecution, TurnExecutionStep,
    };
    let check =
        TurnExecution::Runtime {
            conversation: agent.conversation.conversation_id.as_deref().map(|id| {
                RuntimeConversation {
                    id,
                    has_text: !id.trim().is_empty(),
                }
            }),
            generation: agent.conversation.runtime_generation,
        };
    match turn_execution(check) {
        TurnExecutionStep::Target(conversation, runtime_generation) => Ok(AgentRuntimeTarget {
            agent_id: agent.id.clone(),
            conversation_id: conversation.to_owned(),
            runtime_generation,
        }),
        TurnExecutionStep::MissingGeneration => Err(AgentOperationError::Corrupt(
            "runtime generation is absent".into(),
        )),
        _ => Err(AgentOperationError::Corrupt(
            "conversation identity is absent".into(),
        )),
    }
}

pub(super) fn new_operation(
    sequence: u64,
    target: &AgentRuntimeTarget,
    turn_sequence: u64,
    intent: AgentOperationIntent,
    at: &str,
) -> Result<super::AgentOperationRecord, AgentOperationError> {
    super::AgentOperationRecord::new(
        sequence,
        target.runtime_generation,
        turn_sequence,
        intent,
        at.to_owned(),
    )
    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))
}

pub(super) fn operation_log(
    agent: &Agent,
    sequence: u64,
) -> Result<AgentLogKind, AgentOperationError> {
    let operation = agent
        .conversation
        .operation
        .as_ref()
        .filter(|operation| operation.sequence == sequence)
        .ok_or_else(|| AgentOperationError::Corrupt("operation fence is absent".into()))?;
    Ok(AgentLogKind::OperationDeliveryChanged {
        operation_sequence: sequence,
        operation: operation.intent.kind(),
        state: operation.state,
    })
}

fn active_turn(agent: &Agent) -> Result<u64, AgentOperationError> {
    agent
        .conversation
        .active_turn
        .filter(|turn| *turn > 0)
        .ok_or(AgentOperationError::NoActiveTurn)
}

pub(super) fn next_sequence(current: u64) -> Result<u64, AgentOperationError> {
    current
        .checked_add(1)
        .ok_or_else(|| AgentOperationError::Corrupt("agent sequence overflow".into()))
}

fn runtime_decision(decision: super::AgentApprovalDecision) -> PermissionDecision {
    match decision {
        super::AgentApprovalDecision::Allow => PermissionDecision::Allow,
        super::AgentApprovalDecision::Deny => PermissionDecision::Deny,
        super::AgentApprovalDecision::Abort => PermissionDecision::Abort,
    }
}
