//! Authority to reconnect restored conversations before final Sandbox activation.

use crate::sandbox::ProviderRequest;

use super::{Agent, AgentStatus, Sandbox, SandboxStatus};
use crate::lifecycle::{MajorOpKind, OpExecPhase};

impl<Request: ProviderRequest> Sandbox<Request> {
    /// A restored connection can attach once the numbered operation has published Active.
    pub fn restored_connection_is_ready(&self, agent: &Agent) -> bool {
        self.status == SandboxStatus::Active
            && self.operation_lease().is_some_and(|lease| {
                lease.phase == OpExecPhase::Executing
                    && matches!(
                        lease.op_kind,
                        MajorOpKind::ReviveSandbox | MajorOpKind::UpdateSandboxImage
                    )
            })
            && self.id == agent.sandbox_id
            && self.owner == agent.owner
            && matches!(
                agent.status,
                AgentStatus::Ready | AgentStatus::Working | AgentStatus::WaitingApproval
            )
            && agent.requested_stop_reason.is_none()
            && agent
                .conversation
                .conversation_id
                .as_ref()
                .is_some_and(|id| !id.trim().is_empty())
            && self.credential.delivered
            && self.runtime.as_ref().is_some_and(|runtime| {
                runtime.provision_generation.is_some_and(|generation| {
                    generation > 0 && agent.conversation.runtime_generation == Some(generation)
                })
            })
    }
}
