use std::collections::BTreeMap;

use crate::linear_input::rules::{linear_metadata, linear_predecessor};
use crate::operation_admission::rules::{message_status, MessageStatus};

use super::{require_granted, AgentOperationService, MAX_OPERATION_COMMIT_RETRIES};
use crate::AgentOperationReceipt;
use layer2_core::sandbox::AgentOperationError;
use layer2_core::{AgentId, Caller, RuntimeCapability};

impl AgentOperationService {
    /// Start a turn only while the exact predecessor still owns the conversation.
    // formal: core — Keep the exact optional predecessor at admission. | linear_input::rules::linear_predecessor
    pub(crate) async fn execute_linear_message(
        &self,
        caller: &Caller,
        id: &AgentId,
        text: String,
        previous_turn_sequence: Option<u64>,
        metadata: BTreeMap<String, String>,
        task_acceptance: Option<&layer2_core::sandbox::task_acceptance::TaskAcceptanceIntent>,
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
            let latest_turn = self
                .store
                .agent_latest_started_turn(&current)
                .await
                .map_err(super::operation_store_error)?;
            if !linear_predecessor(latest_turn, previous_turn_sequence) {
                return Err(AgentOperationError::PreviousTurnConflict);
            }
            self.require_first_message_settled(&current)?;
            self.require_dispatch_available(&current)?;
            if !matches!(message_status(current.status), Some(MessageStatus::Ready)) {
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
                Err(AgentOperationError::Conflict) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(AgentOperationError::Conflict)
    }
}

// formal: core — Compare the actual Unicode scalar lengths of every metadata entry. | linear_input::rules::linear_metadata
pub(super) fn valid_metadata(metadata: &BTreeMap<String, String>) -> bool {
    let lengths: Vec<_> = metadata
        .iter()
        .map(|(key, value)| (key.chars().count(), value.chars().count()))
        .collect();
    linear_metadata(&lengths)
}
