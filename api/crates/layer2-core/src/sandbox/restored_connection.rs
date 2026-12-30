#[cfg(test)]
use super::{Agent, AgentStatus, Sandbox, SandboxStatus};
#[cfg(test)]
use super::lifecycle::{MajorOpKind, OpExecPhase};
pub use cma_sandbox_domain::sandbox::restored_connection::*;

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
