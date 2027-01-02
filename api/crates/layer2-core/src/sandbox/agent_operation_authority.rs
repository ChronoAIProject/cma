use cma_operation_runner::fenced_timeout::turn_input_rules::{
    TurnAgentIdentity, TurnAuthoritySource, TurnInputAuthority, TurnInputCaller,
    TurnInputPermission, TurnOwnedAction, TurnOwnedObservation, TurnOwnedRefusal,
    turn_authority_source, turn_input_permission, turn_owned_agent,
};

use super::*;
use crate::Capability;
use crate::resource_access::{AccessDecision, ResourceCapability};

impl AgentOperationService {
    // formal: open — The settings and command fences retain their current authority checks and error mapping. | cma_operation_runner::fenced_timeout::turn_input_rules::turn_input_permission
    pub(in crate::sandbox) fn require_owner_authority(
        &self,
        caller: &Caller,
    ) -> Result<(), AgentOperationError> {
        use TurnAuthoritySource as Source;
        use TurnInputAuthority as Seen;
        use TurnInputPermission as Next;

        let completed = match turn_authority_source(
            self.settings_authority.as_ref(),
            self.execution_authority.as_ref(),
        ) {
            Source::Settings(authority) => {
                if !matches!(
                    compare_callers(authority.caller(), caller, |expected, actual| {
                        Seen::SettingsCaller(expected, actual)
                    }),
                    Next::CheckSettings
                ) {
                    return Err(AgentOperationError::Forbidden);
                }
                turn_input_permission(Seen::SettingsFence(authority.fence().require_current()))
            }
            Source::Execution(authority) => {
                if !matches!(
                    compare_callers(authority.caller(), caller, |expected, actual| {
                        Seen::ExecutionCaller(expected, actual)
                    }),
                    Next::CheckExecution
                ) {
                    return Err(AgentOperationError::Forbidden);
                }
                turn_input_permission(Seen::ExecutionFence(
                    authority.fence().require_current().is_ok(),
                ))
            }
            Source::Personal => turn_input_permission(Seen::Personal(
                caller.authorization.allows(Capability::UseOwnSandboxes),
            )),
        };

        match completed {
            Next::Accept => Ok(()),
            Next::Forbidden => Err(AgentOperationError::Forbidden),
            Next::SettingsError(error) => Err(
                super::super::agent_settings_authority::operation_error(error),
            ),
            Next::CheckSettings | Next::CheckExecution => {
                unreachable!("the caller was already checked")
            }
        }
    }

    // formal: blocked — Read the original scoped lineage or personal Agent. | retained authority snapshot and AgentStore awaits | turn_authority_source selects the read and turn_owned_agent checks exact identity, personal access and the stop result. | sandbox::agent_reads_tests::command_admission_tests::execution::shared_admin_executes_once_with_actual_actor_and_retained_owner
    pub(in crate::sandbox) async fn owned_agent(
        &self,
        caller: &Caller,
        id: &AgentId,
    ) -> Result<(Agent, Option<crate::sandbox::Sandbox>), AgentOperationError> {
        use TurnAuthoritySource as Source;
        use TurnOwnedAction as Next;
        use TurnOwnedObservation as Seen;

        let read = match turn_authority_source(
            self.settings_authority.as_ref(),
            self.execution_authority.as_ref(),
        ) {
            Source::Settings(authority) => {
                self.require_owner_authority(caller)?;
                Seen::Scoped(
                    authority
                        .current_snapshot()
                        .await
                        .map_err(super::super::agent_settings_authority::operation_error)
                        .map(|snapshot| {
                            let lineage = snapshot.lineage;
                            (lineage.agent.map(observe_agent), lineage.sandbox)
                        }),
                )
            }
            Source::Execution(authority) => {
                self.require_owner_authority(caller)?;
                Seen::Scoped(
                    authority
                        .current_snapshot()
                        .await
                        .map_err(super::super::agent_io::execution_authority::operation_error)
                        .map(|snapshot| {
                            let lineage = snapshot.lineage;
                            (lineage.agent.map(observe_agent), lineage.sandbox)
                        }),
                )
            }
            Source::Personal => Seen::Personal(
                AgentStore::get_agent(self.store.as_ref(), id)
                    .await
                    .map_err(operation_store_error)
                    .map(|agent| agent.map(observe_agent)),
            ),
        };
        let selected = match turn_owned_agent(id.as_str(), read) {
            Next::CheckPersonal(identity, agent) => {
                let allowed = AccessDecision::personal(caller, &agent.owner)
                    .allows(ResourceCapability::Interact);
                turn_owned_agent(
                    id.as_str(),
                    Seen::PersonalAccess {
                        identity,
                        agent,
                        allowed,
                    },
                )
            }
            answer => answer,
        };
        match selected {
            Next::Ready(agent, parent) => Ok((agent, parent)),
            Next::Refused(TurnOwnedRefusal::Read(error)) => Err(error),
            Next::Refused(TurnOwnedRefusal::NotFound) => Err(AgentOperationError::NotFound),
            Next::Refused(TurnOwnedRefusal::Stopping(status)) => {
                Err(AgentOperationError::StatusConflict { status })
            }
            Next::CheckPersonal(..) => unreachable!("personal authority was already checked"),
        }
    }
}

// formal: no decision — Read the exact Agent identifier, stop presence and original status and carry the whole Agent.
fn observe_agent(agent: Agent) -> (TurnAgentIdentity<AgentStatus>, Agent) {
    let identity = TurnAgentIdentity {
        id: agent.id.as_str().to_owned(),
        stopping: agent.requested_stop_reason.is_some(),
        status: agent.status,
    };
    (identity, agent)
}

// formal: open — Enumerate both original capability sets independently in their stable order. | cma_operation_runner::fenced_timeout::turn_input_rules::turn_input_permission
fn compare_callers(
    expected: &Caller,
    actual: &Caller,
    observe: for<'a> fn(TurnInputCaller<'a>, TurnInputCaller<'a>) -> TurnInputAuthority<'a, ()>,
) -> TurnInputPermission<()> {
    let expected_grants: Vec<u32> = expected
        .authorization
        .iter()
        .map(|grant| grant as u32)
        .collect();
    let actual_grants: Vec<u32> = actual
        .authorization
        .iter()
        .map(|grant| grant as u32)
        .collect();
    turn_input_permission(observe(
        TurnInputCaller {
            subject: expected.subject.as_str(),
            grants: &expected_grants,
        },
        TurnInputCaller {
            subject: actual.subject.as_str(),
            grants: &actual_grants,
        },
    ))
}
