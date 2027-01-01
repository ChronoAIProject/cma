use super::{
    control_rules::{
        active_target, offers_send_now, runtime_support, supported_control, SendNow, Support,
    },
    reading_rules::{admitted_before_agent, controlled_response},
    record::{credential as credential_kind, holder, moment, response as response_view},
    *,
};
use crate::agent_command_worker::work_state;
use layer2_core::{RuntimeCapabilities, RuntimeCapability};

/// Runtime support only. This observation grants no operation authority and
/// does not claim that an approval is pending or the target remains active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseControlRuntimeSupport {
    pub cancel: bool,
    pub steer: bool,
    pub resolve_approval: bool,
}

impl ResponseControlRuntimeSupport {
    // formal: core — Say which controls the runtime supports. | Runtime capabilities of cma-types | Read the three capabilities. | agent_command_service::control_rules::runtime_support
    pub(super) fn from_runtime(runtime: &RuntimeCapabilities) -> Self {
        let Support {
            cancel,
            steer,
            resolve_approval,
        } = runtime_support(
            runtime.supports(RuntimeCapability::Conversation),
            runtime.supports(RuntimeCapability::Interrupt),
            runtime.supports(RuntimeCapability::Steer),
        );
        Self {
            cancel,
            steer,
            resolve_approval,
        }
    }

    // formal: core — Say whether the runtime supports this control. | In-memory record | Read the kind of the command. | agent_command_service::control_rules::supported_control
    pub(super) fn supports(&self, command: &AgentCommand) -> bool {
        supported_control(
            Support {
                cancel: self.cancel,
                steer: self.steer,
                resolve_approval: self.resolve_approval,
            },
            work(command),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResponseControlObservation {
    pub response: CommandStatusView,
    pub target: Option<TargetedResponse>,
    pub agent_revision: u64,
    pub target_active: bool,
    pub runtime_support: ResponseControlRuntimeSupport,
    /// A fresh mutation still checks the selected input and its author.
    pub send_now: bool,
}

impl AgentCommandService {
    /// Safe history read scoped to the exact current Agent and owner. Queued
    /// responses have no target until a durable dispatch binds a turn.
    // formal: no decision — Observe without an account standing of the opening request.
    pub async fn observe_response_controls(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        agent_id: &AgentId,
        response_id: &AgentResponseId,
    ) -> Result<ResponseControlObservation, CommandAdmissionError> {
        self.observe_response_controls_with_opening(
            context,
            credential,
            agent_id,
            response_id,
            None,
        )
        .await
    }

    // formal: core — Show what can be done with a response under the current history access. | ResourceAccessService and AgentCommandStore | The record is fenced before it is read. A record of another response, holder or earlier Agent is not found. The state of the Sandbox is asked only after the offer is allowed. Also decided by agent_command_service::reading_rules::admitted_before_agent, agent_command_service::control_rules::active_target, agent_command_service::control_rules::offers_send_now. | agent_command_service::reading_rules::controlled_response
    pub async fn observe_response_controls_with_opening(
        &self,
        context: &CallerContext,
        credential: Option<&str>,
        agent_id: &AgentId,
        response_id: &AgentResponseId,
        opening: Option<&layer2_core::account_deletion::OpeningAccountStanding>,
    ) -> Result<ResponseControlObservation, CommandAdmissionError> {
        let resource = ResourceTarget::Agent {
            agent_id: agent_id.clone(),
        };
        let capability = ResourceCapability::ViewHistory;
        let authorized = bounded(self.access.authorize_for_purpose_with_opening_standing(
            context,
            credential,
            &resource,
            capability,
            AccessPurpose::Read,
            opening,
        ))
        .await??;
        let result = self
            .with_authority_bound(
                &authorized,
                capability,
                self.store.get_response_command(response_id),
            )
            .await;
        self.fence(&authorized, &resource, capability).await?;
        let record = result??.ok_or(CommandLedgerError::NotFound)?;
        record.validate()?;
        let agent = authorized
            .snapshot
            .lineage
            .agent
            .as_ref()
            .ok_or(CommandLedgerError::Corrupt)?;
        let owner = authorized
            .snapshot
            .scope(&resource)
            .map_err(ResourceAccessError::from)?
            .owner;
        if !controlled_response(
            response_view(&record),
            response_id.as_str(),
            holder(agent_id, &owner),
        ) {
            return Err(CommandLedgerError::NotFound.into());
        }
        if admitted_before_agent(
            moment(&record.receipt.admitted_at).ok_or(CommandLedgerError::Corrupt)?,
            moment(&agent.created_at).ok_or(CommandLedgerError::Corrupt)?,
        ) {
            return Err(CommandLedgerError::NotFound.into());
        }
        let response = CommandStatusView::from_record(&record);
        let target = response
            .turn_sequence
            .map(|turn_sequence| TargetedResponse {
                response_id: response_id.clone(),
                turn_sequence,
            });
        let target_active = active_target(
            work_state(response.status),
            response.turn_sequence,
            agent.conversation.active_turn,
        );
        let runtime_support = ResponseControlRuntimeSupport::from_runtime(&agent.capabilities);
        let offered = offers_send_now(SendNow {
            target_active,
            may_cancel: runtime_support.cancel,
            credential: credential_kind(&context.credential_source),
            store_supports: self.store.supports_queued_interrupt(),
            needs_money: self.require_unfunded_admission().is_err(),
            may_operate: authorized
                .decision
                .require(ResourceCapability::OperateAgent)
                .is_ok(),
            may_interact: authorized
                .decision
                .require(ResourceCapability::Interact)
                .is_ok(),
        });
        let send_now = if offered {
            active_for_queued_interrupt(agent, authorized.snapshot.lineage.sandbox.status)
        } else {
            false
        };
        Ok(ResponseControlObservation {
            send_now,
            target_active,
            response,
            target,
            agent_revision: agent.revision,
            runtime_support,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layer2_core::resource_access::CredentialSource;

    #[test]
    fn send_now_is_hidden_for_binding_delegated_and_read_only_credentials() {
        for source in [
            CredentialSource::Binding,
            CredentialSource::delegated("test-grant"),
            CredentialSource::RequestBoundRead {
                expires_at: std::time::SystemTime::now() + std::time::Duration::from_secs(30),
            },
        ] {
            assert!(!caller_rules::send_now_credential(credential_kind(&source)));
        }
        for source in [
            CredentialSource::Retained,
            CredentialSource::Independent { expires_at: None },
            CredentialSource::IdentityProxy {
                grant_digest: [1; 32],
            },
        ] {
            assert!(caller_rules::send_now_credential(credential_kind(&source)));
        }
    }
}
