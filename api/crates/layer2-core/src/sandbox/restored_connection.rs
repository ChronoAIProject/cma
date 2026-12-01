//! Authority to reconnect restored conversations before final Sandbox activation.

use super::lifecycle::{MajorOpKind, OpExecPhase};
use super::{Agent, AgentStatus, Sandbox, SandboxStatus};

impl Sandbox {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle::ActiveOpLease;
    use crate::sandbox::lifecycle_test_support::agent;
    use crate::sandbox::runtime_update_test_support::native;

    #[test]
    fn restored_native_connection_requires_exact_generation_lineage_and_active_publication() {
        let mut sandbox = native();
        let mut agent = agent("restored", "original-conversation", 1);
        agent.sandbox_id = sandbox.id.clone();
        agent.owner = sandbox.owner.clone();
        agent.conversation.runtime_generation = Some(1);
        sandbox.hydrate_operation_lease(ActiveOpLease::successor(
            None,
            "fixture-update".into(),
            MajorOpKind::UpdateSandboxImage,
            "fixture-member".into(),
            1,
        ));
        sandbox.status = SandboxStatus::Rotating;
        assert!(!sandbox.restored_connection_is_ready(&agent));
        sandbox.status = SandboxStatus::Active;
        assert!(sandbox.restored_connection_is_ready(&agent));
        for invalid in [
            "generation",
            "owner",
            "sandbox",
            "starting",
            "missing-conversation",
            "cleanup",
        ] {
            let mut foreign = agent.clone();
            match invalid {
                "generation" => foreign.conversation.runtime_generation = Some(2),
                "owner" => foreign.owner = crate::SubjectId("foreign".into()),
                "sandbox" => foreign.sandbox_id = crate::SandboxId("foreign".into()),
                "starting" => foreign.status = AgentStatus::Starting,
                "missing-conversation" => foreign.conversation.conversation_id = None,
                "cleanup" => foreign.status = AgentStatus::Deleting,
                _ => unreachable!(),
            }
            assert!(!sandbox.restored_connection_is_ready(&foreign), "{invalid}");
        }
        let mut rollback = sandbox.operation_lease().unwrap().clone();
        rollback.phase = OpExecPhase::FencingRollback;
        sandbox.hydrate_operation_lease(Some(rollback));
        assert!(!sandbox.restored_connection_is_ready(&agent));
    }
}
