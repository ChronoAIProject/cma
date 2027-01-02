use std::collections::BTreeMap;

use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_execution, TurnExecution, TurnExecutionStep,
};

use super::{
    prompt_phase, require_granted, retry_conversation_bind, AgentOperationService,
    MAX_OPERATION_COMMIT_RETRIES,
};
use crate::sandbox::{Agent, AgentOperationError, AgentOperationReceipt, AgentStatus};
use crate::{AgentId, Caller, RuntimeCapability};

impl AgentOperationService {
    /// Start a turn only while the exact predecessor still owns the conversation.
    pub(in crate::sandbox) async fn execute_linear_message(
        &self,
        caller: &Caller,
        id: &AgentId,
        text: String,
        previous_turn_sequence: Option<u64>,
        metadata: BTreeMap<String, String>,
        task_acceptance: Option<&crate::sandbox::task_acceptance::TaskAcceptanceIntent>,
    ) -> Result<AgentOperationReceipt, AgentOperationError> {
        self.require_owner_authority(caller)?;
        self.validate_message(&text)?;
        if !valid_metadata(&metadata) {
            return Err(AgentOperationError::InvalidRequest(
                "turn metadata is invalid".into(),
            ));
        }
        for _ in 0..MAX_OPERATION_COMMIT_RETRIES {
            let (current, parent_snapshot) = self.owned_agent(caller, id).await?;
            let parent_snapshot = self.connected_parent(&current, parent_snapshot).await?;
            require_granted(&current, [RuntimeCapability::Conversation])?;
            let predecessor = TurnExecution::Predecessor {
                expected: previous_turn_sequence,
                observed: self.latest_turn(&current).await?,
            };
            if turn_execution(predecessor) == TurnExecutionStep::PreviousTurnConflict {
                return Err(AgentOperationError::PreviousTurnConflict);
            }
            self.require_first_message_settled(&current)?;
            self.require_dispatch_available(&current)?;
            if turn_execution(TurnExecution::Prompt {
                phase: prompt_phase(current.status),
                linear: true,
            }) != TurnExecutionStep::Ready
            {
                return Err(AgentOperationError::StatusConflict {
                    status: current.status,
                });
            }
            let (parent, queues) = self.check_parent_admission(&current, &parent_snapshot)?;
            if queues {
                return Err(AgentOperationError::StatusConflict {
                    status: current.status,
                });
            }
            match self
                .fence_message(
                    current,
                    text.clone(),
                    parent,
                    metadata.clone(),
                    task_acceptance,
                )
                .await
            {
                Ok(prepared) => return self.dispatch_prepared(prepared).await,
                Err(error) if retry_conversation_bind(&error) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }

    async fn latest_turn(&self, agent: &Agent) -> Result<Option<u64>, AgentOperationError> {
        self.store
            .agent_latest_started_turn(agent)
            .await
            .map_err(super::operation_store_error)
    }
}

pub(super) fn valid_metadata(metadata: &BTreeMap<String, String>) -> bool {
    metadata.len() <= 16
        && metadata
            .iter()
            .all(|(key, value)| key.chars().count() <= 64 && value.chars().count() <= 512)
}
