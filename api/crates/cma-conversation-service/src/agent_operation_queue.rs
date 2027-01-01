use layer2_core::sandbox::{
    AgentRuntimeInput as ConversationInput,
    AgentRuntimeContentBlock as ContentBlock,
    AgentRuntimePromptIdentity as PromptIdentity,
};

use crate::operation_queue::rules::{
    queue_dispatch, queue_parent, queue_sequences, AgentBinding, Dispatch, DispatchPlan, Item,
    Parent, ParentGate, QueueSequenceError,
};
use layer2_core::sandbox::agent_operation_queue::propose_stale_queue_recovery;
use layer2_core::{AgentId, RuntimeCapability};

use super::agent_operation_dispatch::{
    new_operation, operation_log, runtime_target, PreWriteRollback,
    PreparedAgentOperation,
};
use layer2_core::sandbox::queued_message_origin;
use layer2_core::sandbox::store::SandboxMutationGuard;
use super::{
    Agent, AgentLogKind, AgentOperationError, AgentOperationIntent, AgentOperationReceipt,
    AgentOperationService, AgentStatus, Sandbox,
};

impl AgentOperationService {
    /// Dispatch an existing FIFO item once its parent has published Active.
    // formal: core — Dispatch the original FIFO item after its checked admission and durable fence. | operation_queue::rules::queue_sequences
    pub async fn dispatch_lifecycle_queued_message(
        &self,
        sandbox: &Sandbox,
        agent_id: &AgentId,
        queued_message_sequence: u64,
        at: String,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        let current = self.read_operation_agent(agent_id).await?;
        let prepared = self
            .fence_lifecycle_queue_item(sandbox, current, queued_message_sequence, at)
            .await?;
        self.dispatch_prepared(prepared).await
    }

    /// Retire a dispatch fence whose runtime-write outcome outlived its grace period.
    ///
    /// This never retries the runtime input. Later runtime evidence or a late confirmed
    /// receipt may still promote the operation and queue item to a delivered state.
    // formal: no decision — Read the Agent and submit the exact recovery proposal under the captured parent guard, propagating the original errors.
    pub async fn recover_stale_lifecycle_queue_dispatch(
        &self,
        sandbox: &Sandbox,
        agent_id: &AgentId,
        queued_message_sequence: u64,
        at: String,
    ) -> Result<(), AgentOperationError> {
        let current = self.read_operation_agent(agent_id).await?;
        let (next_agent, log) =
            propose_stale_queue_recovery(sandbox, &current, queued_message_sequence, &at)?;
        self.commit_admission(
            &current,
            next_agent,
            vec![log],
            at,
            SandboxMutationGuard::capture(sandbox),
        )
        .await
        .map(|_| ())
    }

    // formal: core — Fence the selected FIFO item with consecutive operation and turn sequences. | operation_queue::rules::queue_sequences
    async fn fence_lifecycle_queue_item(
        &self,
        sandbox: &Sandbox,
        current: Agent,
        queued_message_sequence: u64,
        at: String,
    ) -> Result<PreparedAgentOperation, AgentOperationError> {
        let queue_index = require_queue_dispatchable(sandbox, &current, queued_message_sequence)?;
        self.require_model_credit()?;
        let target = runtime_target(&current)?;
        let (operation_sequence, turn_sequence) =
            queue_sequences(current.conversation.last_seq).map_err(|error| {
                let detail = match error {
                    QueueSequenceError::OperationOverflow => "agent sequence overflow",
                    QueueSequenceError::TurnOverflow => "agent turn sequence overflow",
                };
                AgentOperationError::Corrupt(detail.into())
            })?;
        let content = current.conversation.queued_messages[queue_index]
            .content
            .clone();
        let mut next_agent = current.clone();
        let queued = &mut next_agent.conversation.queued_messages[queue_index];
        queued
            .fence_dispatch(at.clone())
            .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        next_agent.conversation.operation = Some(new_operation(
            operation_sequence,
            &target,
            turn_sequence,
            AgentOperationIntent::send_message(&content),
            &at,
        )?);
        next_agent.conversation.active_turn = Some(turn_sequence);
        next_agent
            .transition(AgentStatus::Working, at.clone(), None)
            .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
        let logs = vec![
            operation_log(&next_agent, operation_sequence)?,
            AgentLogKind::TurnStarted {
                model: Some(current.settings().model),
                turn_sequence,
                origin_key: Some(queued_message_origin(queued_message_sequence)),
            },
            AgentLogKind::StatusChanged {
                from: AgentStatus::Ready,
                to: AgentStatus::Working,
            },
        ];
        self.commit_admission(
            &current,
            next_agent,
            logs,
            at,
            SandboxMutationGuard::capture(sandbox),
        )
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
            required: vec![RuntimeCapability::Conversation],
            input: ConversationInput::RecoverablePrompt {
                content: vec![ContentBlock::from(content)],
                prompt_id,
            },
            rollback: PreWriteRollback::NewTurn,
            queued_message_sequence: Some(queued_message_sequence),
        })
    }
}

// formal: core — Observe exact parent and original FIFO before admitting a durable dispatch. | operation_queue::rules::queue_dispatch
fn require_queue_dispatchable(
    sandbox: &Sandbox,
    agent: &Agent,
    queued_message_sequence: u64,
) -> Result<usize, AgentOperationError> {
    let binding = AgentBinding {
        sandbox: agent.sandbox_id.as_str(),
        owner: agent.owner.as_str(),
    };
    let parent = Parent {
        sandbox: sandbox.id.as_str(),
        owner: sandbox.owner.as_str(),
        status: sandbox.status,
    };
    match queue_parent(binding, parent) {
        ParentGate::Missing => return Err(AgentOperationError::NotFound),
        ParentGate::Inactive => return Err(AgentOperationError::StaleWorkAuthority),
        ParentGate::Current => {}
    }
    let dispatch = Dispatch {
        status: agent.status,
        active_turn: agent.conversation.active_turn,
        settled: agent.work.is_settled(),
        stop_requested: agent.requested_stop_reason.is_some(),
        delivery: agent
            .conversation
            .operation
            .as_ref()
            .map(|operation| operation.state),
    };
    let items: Vec<_> = agent
        .conversation
        .queued_messages
        .iter()
        .map(|item| Item {
            sequence: item.sequence,
            state: item.state,
            payload: item.payload_sha256.as_str(),
            fenced_at: item.dispatch_fenced_at.as_deref(),
        })
        .collect();
    match queue_dispatch(dispatch, &items, queued_message_sequence) {
        DispatchPlan::Fence(index) => Ok(index),
        DispatchPlan::Status => Err(AgentOperationError::StatusConflict {
            status: agent.status,
        }),
        DispatchPlan::Conflict => Err(AgentOperationError::Conflict),
        DispatchPlan::Absent => Err(AgentOperationError::InvalidRequest(
            "queued message is absent".into(),
        )),
    }
}
