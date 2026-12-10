use super::{control_error, require, AgentService, AgentServiceError};
use crate::{
    now_rfc3339,
    sandbox::{
        store::{
            AgentControlResult, AgentControlStoreError, AgentControlTarget, AgentDeleteRequest,
            AgentStopRequest,
        },
        Agent, AgentStopReason,
    },
    AgentId, Caller,
};

const CONTROL_REVISION_RETRIES: usize = 4;

fn same_control_target(previous: &Agent, refreshed: &Agent) -> bool {
    refreshed.revision > previous.revision
        && refreshed.id == previous.id
        && refreshed.sandbox_id == previous.sandbox_id
        && refreshed.workspace_id == previous.workspace_id
        && refreshed.worktree_id == previous.worktree_id
        && refreshed.owner == previous.owner
        && refreshed.status == previous.status
        && refreshed.conversation.runtime_generation == previous.conversation.runtime_generation
        && refreshed.work.operation_fence == previous.work.operation_fence
}

impl AgentService {
    pub async fn stop(
        &self,
        caller: &Caller,
        id: &AgentId,
        reason: AgentStopReason,
    ) -> Result<Agent, AgentServiceError> {
        let scheduled = self.schedule_stop(caller, id, reason).await?;
        self.fence_stop(scheduled.into_agent()).await
    }

    async fn schedule_stop(
        &self,
        caller: &Caller,
        id: &AgentId,
        reason: AgentStopReason,
    ) -> Result<AgentControlResult, AgentServiceError> {
        require(caller)?;
        let mut agent = self.owned_agent(caller, id).await?;
        for attempt in 0..CONTROL_REVISION_RETRIES {
            match self
                .store
                .schedule_agent_stop(AgentStopRequest {
                    target: AgentControlTarget::from(&agent),
                    reason: reason.clone(),
                    requested_at: now_rfc3339(),
                })
                .await
            {
                Ok(result) => return Ok(result),
                Err(AgentControlStoreError::Conflict) if attempt + 1 < CONTROL_REVISION_RETRIES => {
                    let refreshed = self.owned_agent(caller, id).await?;
                    if !same_control_target(&agent, &refreshed) {
                        return Err(AgentServiceError::ControlConflict);
                    }
                    agent = refreshed;
                }
                Err(error) => return Err(control_error(error)),
            }
        }
        Err(AgentServiceError::ControlConflict)
    }

    async fn fence_stop(&self, scheduled: Agent) -> Result<Agent, AgentServiceError> {
        self.runtimes
            .fence(&scheduled.id, scheduled.work.next_fence)
            .await
            .map_err(super::support::runtime_error)?;
        Ok(scheduled)
    }

    pub async fn delete(&self, caller: &Caller, id: &AgentId) -> Result<Agent, AgentServiceError> {
        self.schedule_delete(caller, id)
            .await
            .map(AgentControlResult::into_agent)
    }

    async fn schedule_delete(
        &self,
        caller: &Caller,
        id: &AgentId,
    ) -> Result<AgentControlResult, AgentServiceError> {
        require(caller)?;
        let mut agent = self.owned_agent(caller, id).await?;
        for attempt in 0..CONTROL_REVISION_RETRIES {
            match self
                .store
                .schedule_agent_delete(AgentDeleteRequest {
                    target: AgentControlTarget::from(&agent),
                    requested_at: now_rfc3339(),
                })
                .await
            {
                Ok(result) => return Ok(result),
                Err(AgentControlStoreError::Conflict) if attempt + 1 < CONTROL_REVISION_RETRIES => {
                    let refreshed = self.owned_agent(caller, id).await?;
                    if !same_control_target(&agent, &refreshed) {
                        return Err(AgentServiceError::ControlConflict);
                    }
                    agent = refreshed;
                }
                Err(error) => return Err(control_error(error)),
            }
        }
        Err(AgentServiceError::ControlConflict)
    }
}

#[cfg(feature = "qualification-hooks")]
impl AgentService {
    pub async fn stop_with_checkpoint(
        &self,
        caller: &Caller,
        id: &AgentId,
        reason: AgentStopReason,
        context: crate::qualification::ControlContext,
        checkpoint: &dyn crate::qualification::ControlCheckpoint,
    ) -> Result<Agent, AgentServiceError> {
        let scheduled = self.schedule_stop(caller, id, reason).await?;
        checkpoint
            .after_schedule(context, (&scheduled).into())
            .await;
        self.fence_stop(scheduled.into_agent()).await
    }

    pub async fn delete_with_result(
        &self,
        caller: &Caller,
        id: &AgentId,
    ) -> Result<AgentControlResult, AgentServiceError> {
        self.schedule_delete(caller, id).await
    }
}
