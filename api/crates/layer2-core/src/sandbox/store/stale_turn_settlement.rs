//! Build a terminal mutation from an exact, durably drained producer seal.
use cma_conversation_domain::turn_custody::{
    blocks_stale_turn, is_unconfirmed_message, stops_turn, TurnOperation,
};
use layer3_adapter::{
    stale_turn::{SealedOutput, StaleTurnSeal, StaleTurnTarget},
    AgentSlot, ConversationUpdate, RuntimeHandle,
};
use sha2::{Digest, Sha256};

use crate::{
    agent_ownership::{OwnershipToken, PROTOCOL_VERSION},
    sandbox::{
        agent_failure_projection::AGENT_TURN_NO_PROGRESS,
        agent_io::{AdmittedAgentCommand, AgentOwner, AgentResponseStatus, CommandDispatch},
        conversation_fold::{fold_update, FoldedConversationUpdate},
        Agent, AgentLogEntry, AgentOperationDelivery, AgentOperationFailure, AgentOperationKind,
        AgentOperationRecord, AgentSkillInstallStatus, AgentStatus, AgentUpdateOutcome, Sandbox,
        SandboxStatus,
    },
    seconds_from_rfc3339,
};

use super::{
    AgentConversationMutation, AgentMessageCheckpoint, AgentMessageSnapshot, SandboxStoreError,
};

/// Exact precommit facts. The store must compare these facts under the current
/// Agent writer and fence the parent and command in the same transaction.
pub struct StaleTurnSettlement {
    interrupt: Option<crate::ids::AgentCommandId>,
    snapshot: AgentMessageSnapshot,
    parent: Sandbox,
    command: AdmittedAgentCommand,
    ownership: OwnershipToken,
    proof_sha256: String,
    mutation: AgentConversationMutation,
    checkpoint: AgentMessageCheckpoint,
}

fn position(operation: &AgentOperationRecord) -> TurnOperation {
    TurnOperation {
        sequence: operation.sequence,
        turn: operation.turn_sequence,
        generation: operation.runtime_generation,
    }
}

impl StaleTurnSettlement {
    /// A missing acknowledgement is not evidence of a failed send. It only
    /// qualifies this exact operation for a refusal by the original producer.
    pub fn awaiting_input(agent: &Agent, command: &AdmittedAgentCommand) -> bool {
        let Some(dispatch) = command.work.dispatch.as_ref() else {
            return false;
        };
        let pending = AgentOperationDelivery::DispatchFenced;
        let sent = TurnOperation {
            sequence: dispatch.operation_sequence,
            turn: dispatch.turn_sequence,
            generation: dispatch.runtime_generation,
        };
        dispatch.delivery == pending
            && command
                .work
                .observation
                .as_ref()
                .is_none_or(|o| o.delivery == pending)
            && agent.conversation.operation.as_ref().is_some_and(|op| {
                let unconfirmed =
                    op.intent.kind() == AgentOperationKind::SendMessage && op.state == pending;
                is_unconfirmed_message(position(op), sent, unconfirmed)
            })
    }

    pub fn interrupt(&self) -> Option<&crate::ids::AgentCommandId> {
        self.interrupt.as_ref()
    }

    pub fn snapshot(&self) -> &AgentMessageSnapshot {
        &self.snapshot
    }
    pub fn parent(&self) -> &Sandbox {
        &self.parent
    }
    pub fn command(&self) -> &AdmittedAgentCommand {
        &self.command
    }
    pub fn ownership(&self) -> &OwnershipToken {
        &self.ownership
    }
    pub fn proof_sha256(&self) -> &str {
        &self.proof_sha256
    }
    pub fn mutation(&self) -> &AgentConversationMutation {
        &self.mutation
    }
    pub fn checkpoint(&self) -> &AgentMessageCheckpoint {
        &self.checkpoint
    }

    pub fn owner_matches(owner: &AgentOwner, agent: &Agent) -> bool {
        matches!(
            owner,
            AgentOwner::Person { subject } | AgentOwner::Organization { subject }
                if *subject == agent.owner
        )
    }

    /// Settled turn controls (`Interrupt`, `Steer`, `AnswerApproval`) on the same
    /// active turn and generation must not permanently block stale-turn recovery.
    pub fn operation_blocks(
        operation: &AgentOperationRecord,
        dispatch: &CommandDispatch,
        turn: u64,
        generation: u64,
    ) -> bool {
        let is_turn_control = matches!(
            operation.intent.kind(),
            AgentOperationKind::Interrupt
                | AgentOperationKind::Steer
                | AgentOperationKind::AnswerApproval
        );
        let settled = matches!(
            operation.state,
            AgentOperationDelivery::WriteConfirmed
                | AgentOperationDelivery::ExecutionObserved
                | AgentOperationDelivery::PreWriteFailed
        );
        let dispatched = TurnOperation {
            sequence: dispatch.operation_sequence,
            turn,
            generation,
        };
        let sends_message = operation.intent.kind() == AgentOperationKind::SendMessage;
        blocks_stale_turn(
            position(operation),
            dispatched,
            sends_message,
            is_turn_control && settled,
        )
    }

    /// A missing write acknowledgment may be resolved by a producer seal only
    /// while the original message operation is still identifiable.
    pub fn delivery_allows_probe(
        agent: &Agent,
        command: &AdmittedAgentCommand,
        dispatch: &CommandDispatch,
    ) -> bool {
        use AgentOperationDelivery::{DispatchFenced, ExecutionObserved, WriteConfirmed};

        match command
            .work
            .observation
            .as_ref()
            .map_or(dispatch.delivery, |observation| observation.delivery)
        {
            WriteConfirmed | ExecutionObserved => true,
            DispatchFenced => agent
                .conversation
                .operation
                .as_ref()
                .is_some_and(|operation| {
                    operation.sequence == dispatch.operation_sequence
                        && operation.intent.kind() == AgentOperationKind::SendMessage
                        && matches!(
                            operation.state,
                            DispatchFenced | WriteConfirmed | ExecutionObserved
                        )
                }),
            _ => false,
        }
    }

    pub fn target(
        snapshot: &AgentMessageSnapshot,
        parent: &Sandbox,
        command: &AdmittedAgentCommand,
        owner: &OwnershipToken,
    ) -> Result<StaleTurnTarget, SandboxStoreError> {
        if snapshot
            .checkpoint
            .as_ref()
            .is_some_and(|checkpoint| !checkpoint.assembly.is_empty())
        {
            return Err(SandboxStoreError::Conflict);
        }
        Self::receipt_target(snapshot, parent, command, owner)
    }

    /// Identify the receipt to read for a previously admitted stop.
    pub fn receipt_target(
        snapshot: &AgentMessageSnapshot,
        parent: &Sandbox,
        command: &AdmittedAgentCommand,
        owner: &OwnershipToken,
    ) -> Result<StaleTurnTarget, SandboxStoreError> {
        let agent = &snapshot.agent;
        let command_envelope = &command.receipt.envelope;
        let dispatch = command
            .work
            .dispatch
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let turn = agent
            .conversation
            .active_turn
            .ok_or(SandboxStoreError::Conflict)?;
        let generation = agent
            .conversation
            .runtime_generation
            .ok_or(SandboxStoreError::Conflict)?;
        let conversation_id = agent
            .conversation
            .conversation_id
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        let runtime = parent.runtime.as_ref().ok_or(SandboxStoreError::Conflict)?;
        if agent.status != AgentStatus::Working
            || agent.requested_stop_reason.is_some()
            || agent.work.cleanup_not_before.is_some()
            || agent.operation_lease().is_some()
            || agent
                .work
                .live_skills
                .iter()
                .any(|skill| skill.status == AgentSkillInstallStatus::Pending)
            || owner.agent_id != agent.id
            || owner.protocol != PROTOCOL_VERSION
            || parent.id != agent.sandbox_id
            || parent.owner != agent.owner
            || parent.status != SandboxStatus::Active
            || command.status != AgentResponseStatus::InProgress
            || command_envelope.agent_id != agent.id
            || command_envelope.command.kind() != AgentOperationKind::SendMessage
            || !Self::owner_matches(&command_envelope.owner, agent)
            || dispatch.claim.agent_id != agent.id
            || dispatch.claim.command_id != command_envelope.command_id
            || dispatch.turn_sequence != turn
            || dispatch.runtime_generation != generation
            || !Self::delivery_allows_probe(agent, command, dispatch)
            || agent
                .conversation
                .operation
                .as_ref()
                .is_some_and(|operation| {
                    Self::operation_blocks(operation, dispatch, turn, generation)
                })
            || snapshot.checkpoint.as_ref().is_none_or(|checkpoint| {
                !checkpoint.matches(agent)
                    || (!checkpoint.assembly.is_empty() && checkpoint.output.is_none())
            })
        {
            return Err(SandboxStoreError::Conflict);
        }
        let target = StaleTurnTarget {
            sandbox_id: parent.id.to_string(),
            slot: AgentSlot(agent.id.to_string()),
            runtime: RuntimeHandle(runtime.runtime_id.clone()),
            runtime_boot: runtime.boot_id.clone().ok_or(SandboxStoreError::Conflict)?,
            runtime_generation: runtime
                .provision_generation
                .ok_or(SandboxStoreError::Conflict)?,
            conversation_id: conversation_id.clone(),
            conversation_generation: generation,
            command_id: command_envelope.command_id.to_string(),
            operation_sequence: dispatch.operation_sequence,
            turn_sequence: turn,
            writer_epoch: owner.epoch,
            stream_id: snapshot
                .checkpoint
                .as_ref()
                .and_then(|value| value.output.as_ref())
                .map(|output| output.stream_id.clone()),
        };
        target
            .is_valid()
            .then_some(target)
            .ok_or(SandboxStoreError::Conflict)
    }

    pub fn prepare(
        snapshot: AgentMessageSnapshot,
        parent: Sandbox,
        command: AdmittedAgentCommand,
        ownership: OwnershipToken,
        seal: StaleTurnSeal,
        appended_at: String,
    ) -> Result<Self, SandboxStoreError> {
        Self::prepare_with_stop(
            snapshot,
            parent,
            command,
            ownership,
            seal,
            appended_at,
            None,
        )
    }

    pub fn prepare_with_stop(
        snapshot: AgentMessageSnapshot,
        parent: Sandbox,
        command: AdmittedAgentCommand,
        ownership: OwnershipToken,
        seal: StaleTurnSeal,
        appended_at: String,
        interrupt: Option<crate::ids::AgentCommandId>,
    ) -> Result<Self, SandboxStoreError> {
        let target = Self::receipt_target(&snapshot, &parent, &command, &ownership)?;
        let stopped = TurnOperation {
            sequence: target.operation_sequence,
            turn: target.turn_sequence,
            generation: target.conversation_generation,
        };
        if interrupt.is_some()
            && !snapshot
                .agent
                .conversation
                .operation
                .as_ref()
                .is_some_and(|op| {
                    let confirmed = op.intent.kind() == AgentOperationKind::Interrupt
                        && op.state == AgentOperationDelivery::WriteConfirmed;
                    stops_turn(position(op), stopped, confirmed)
                })
        {
            return Err(SandboxStoreError::Conflict);
        }
        let previous = snapshot
            .checkpoint
            .as_ref()
            .ok_or(SandboxStoreError::Conflict)?;
        previous.validate()?;
        let unwritten = seal.matches_unwritten(&target)
            && interrupt.is_none()
            && previous.assembly.is_empty()
            && Self::awaiting_input(&snapshot.agent, &command);
        if !(unwritten || seal.matches(&target))
            || !seal.matches_durable_output(previous.output.as_ref())
            || (!previous.assembly.is_empty()
                && !matches!(&seal.output, SealedOutput::Through { .. }))
            || seconds_from_rfc3339(&appended_at).is_none()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let proof_bytes = serde_json::to_vec(&(
            &seal,
            &previous.update_id,
            &previous.update_fingerprint,
            previous.after_seq,
            snapshot.agent.revision,
            parent.revision,
            command.revision,
        ))
        .map_err(|_| SandboxStoreError::Conflict)?;
        // Preserve the historical idle-turn digest. A committed cancellation
        // must never confirm a different control against the same checkpoint.
        let mut proof = Sha256::new().chain_update(&proof_bytes);
        if let Some(id) = &interrupt {
            proof.update(id.as_str().as_bytes());
        }
        let proof_sha256 = format!("{:x}", proof.finalize());
        let current = &snapshot.agent;
        let undelivered = "The message could not be delivered. Please send it again.";
        let update = if unwritten {
            ConversationUpdate::Failed {
                message: undelivered.into(),
                capability: Some("input_not_written".into()),
            }
        } else if interrupt.is_some() {
            ConversationUpdate::TurnEnded(layer3_adapter::PromptResponse::new(
                layer3_adapter::TurnStopReason::Cancelled,
            ))
        } else {
            ConversationUpdate::FailedForPrompt {
                prompt_id: target.prompt(),
                message: "The Agent turn ended after it stopped making progress.".into(),
                capability: Some(AGENT_TURN_NO_PROGRESS.into()),
            }
        };
        // A refusal proves no execution. A stop can prove execution only of
        // this prompt, never of a later control.
        let update = if !unwritten
            && current.conversation.operation.as_ref().is_some_and(|op| {
                op.sequence == target.operation_sequence
                    && op.state == AgentOperationDelivery::DispatchFenced
            }) {
            update
        } else {
            update.without_prompt_evidence()
        };
        let FoldedConversationUpdate::Changed(mut change) =
            fold_update(current, &previous.assembly, update, &appended_at, true)
                .map_err(|_| SandboxStoreError::Conflict)?
        else {
            return Err(SandboxStoreError::Conflict);
        };
        if unwritten {
            let operation = change
                .agent
                .conversation
                .operation
                .as_mut()
                .ok_or(SandboxStoreError::Conflict)?;
            let failure =
                AgentOperationFailure::new("input_not_written", undelivered, &appended_at)
                    .map_err(|_| SandboxStoreError::Conflict)?;
            operation
                .mark_pre_write_failed(failure)
                .map_err(|_| SandboxStoreError::Conflict)?;
            change.logs.insert(
                0,
                super::super::agent_operation_dispatch::operation_log(
                    &change.agent,
                    target.operation_sequence,
                )
                .map_err(|_| SandboxStoreError::Conflict)?,
            );
            change.agent.conversation.last_seq = change
                .agent
                .conversation
                .last_seq
                .checked_add(1)
                .ok_or(SandboxStoreError::Conflict)?;
        }
        let agent = change.agent;
        let mutation = AgentConversationMutation {
            admission_guard: None,
            settings_fence: None,
            execution_fence: None,
            trigger_execution_fence: None,
            command_claim: None,
            expected_agent_revision: current.revision,
            expected_last_seq: current.conversation.last_seq,
            runtime_generation: target.conversation_generation,
            agent,
            appended_at: appended_at.clone(),
            agent_logs: change.logs,
        };
        let checkpoint = AgentMessageCheckpoint {
            version: previous.version,
            update_id: uuid::Uuid::new_v4().to_string(),
            update_fingerprint: proof_sha256.clone(),
            native_conversation_id: previous.native_conversation_id.clone(),
            runtime_generation: previous.runtime_generation,
            active_turn: None,
            after_seq: mutation.agent.conversation.last_seq,
            assembly: change.assembly,
            outcome: AgentUpdateOutcome {
                turn_closed: change.turn_closed,
                appended: mutation
                    .agent_logs
                    .iter()
                    .enumerate()
                    .map(|(offset, kind)| AgentLogEntry {
                        agent_id: current.id.clone(),
                        seq: current.conversation.last_seq + offset as u64 + 1,
                        appended_at: appended_at.clone(),
                        kind: kind.clone(),
                    })
                    .collect(),
            },
            output: previous.output.clone(),
        };
        checkpoint.validate()?;
        Ok(Self {
            interrupt,
            snapshot,
            parent,
            command,
            ownership,
            proof_sha256,
            mutation,
            checkpoint,
        })
    }
}

#[cfg(test)]
#[path = "stale_turn_settlement_tests.rs"]
mod tests;
