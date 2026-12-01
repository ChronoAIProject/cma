use super::*;

impl MongoSandboxStore {
    pub(super) async fn schedule_observed_agent_connection_recovery(
        &self,
        request: AgentConnectionRecoveryRequest,
        current: Agent,
    ) -> Result<AgentConnectionRecoveryOutcome, SandboxStoreError> {
        match apply_agent_connection_recovery(&current, &request)? {
            AgentConnectionRecoveryApplication::Complete(outcome) => Ok(outcome),
            AgentConnectionRecoveryApplication::Persist(agent) => {
                match crate::store::agents::save::save_connection_recovery(self, &current, *agent)
                    .await
                {
                    Ok(()) => {
                        self.agent_admitted.notify_one();
                        Ok(AgentConnectionRecoveryOutcome::Scheduled)
                    }
                    Err(SandboxStoreError::Conflict) => {
                        let current = self
                            .get_agent(&request.agent_id)
                            .await?
                            .ok_or(SandboxStoreError::NotFound)?;
                        match apply_agent_connection_recovery(&current, &request)? {
                            AgentConnectionRecoveryApplication::Complete(outcome) => Ok(outcome),
                            AgentConnectionRecoveryApplication::Persist(_) => {
                                Ok(AgentConnectionRecoveryOutcome::Superseded)
                            }
                        }
                    }
                    Err(error) => Err(error),
                }
            }
        }
    }
}
