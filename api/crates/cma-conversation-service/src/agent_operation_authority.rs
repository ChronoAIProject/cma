use super::*;
use crate::resource_access::{AccessDecision, ResourceCapability};
use crate::Capability;
use crate::operation_authority::rules::{operation_authority, operation_caller, OperationAuthority, OperationCaller};

impl AgentOperationService {
    // formal: core — Require the original scoped caller before checking its live fence. | operation_authority::rules::operation_caller
    pub(crate) fn require_owner_authority(
        &self,
        caller: &Caller,
    ) -> Result<(), AgentOperationError> {
        match operation_authority(self.settings_authority.as_ref(), self.execution_authority.as_ref()) {
            OperationAuthority::Settings(authority) => {
                require_original_caller(authority.caller(), caller)?;
                authority.fence().require_current()
                    .map_err(super::super::agent_settings_authority::operation_error)
            }
            OperationAuthority::Command(authority) => {
                require_original_caller(authority.caller(), caller)?;
                authority.fence().require_current().map_err(|_| AgentOperationError::Forbidden)
            }
            OperationAuthority::Personal => caller.authorization
                .allows(Capability::UseOwnSandboxes).then_some(()).ok_or(AgentOperationError::Forbidden),
        }

    }

    pub(crate) async fn owned_agent(
        &self,
        caller: &Caller,
        id: &AgentId,
    ) -> Result<(Agent, Option<crate::sandbox::Sandbox>), AgentOperationError> {
        let lineage = match operation_authority(self.settings_authority.as_ref(), self.execution_authority.as_ref()) {
            OperationAuthority::Settings(authority) => {
                self.require_owner_authority(caller)?;
                Some(authority.current_snapshot().await
                    .map_err(super::super::agent_settings_authority::operation_error)?.lineage)
            }
            OperationAuthority::Command(authority) => {
                self.require_owner_authority(caller)?;
                Some(authority.current_snapshot().await
                    .map_err(super::super::agent_io::execution_authority::operation_error)?.lineage)
            }
            OperationAuthority::Personal => None,
        };
        let (agent, parent) = if let Some(lineage) = lineage {
            let agent = lineage
                .agent
                .filter(|agent| agent.id == *id)
                .ok_or(AgentOperationError::NotFound)?;
            (agent, Some(lineage.sandbox))
        } else {
            let agent = AgentStore::get_agent(self.store.as_ref(), id)
                .await
                .map_err(operation_store_error)?
                .filter(|agent| {
                    agent.id == *id
                        && AccessDecision::personal(caller, &agent.owner)
                            .allows(ResourceCapability::Interact)
                })
                .ok_or(AgentOperationError::NotFound)?;
            (agent, None)
        };
        if agent.requested_stop_reason.is_some() {
            return Err(AgentOperationError::StatusConflict {
                status: agent.status,
            });
        }
        Ok((agent, parent))
    }
}

// formal: core — Compare the exact subject and canonical grants from the two original callers. | operation_authority::rules::operation_caller
fn require_original_caller(expected: &Caller, current: &Caller) -> Result<(), AgentOperationError> {
    let expected_grants: Vec<_> = expected.authorization.iter().map(|grant| grant as isize).collect();
    let current_grants: Vec<_> = current.authorization.iter().map(|grant| grant as isize).collect();
    operation_caller(
        OperationCaller { subject: expected.subject.as_str(), grants: &expected_grants },
        OperationCaller { subject: current.subject.as_str(), grants: &current_grants },
    ).then_some(()).ok_or(AgentOperationError::Forbidden)
}
