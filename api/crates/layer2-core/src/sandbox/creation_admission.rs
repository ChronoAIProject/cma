use super::lifecycle::OpExecPhase;
use super::store::WorkspaceAdmissionKind;
use super::{
    Agent, AgentStatus, Sandbox, SandboxEventKind, SandboxModelError, SandboxReviveCause,
    SandboxStatus,
};

impl WorkspaceAdmissionKind {
    pub fn accepts(self, sandbox: &Sandbox) -> bool {
        match self {
            Self::Manual | Self::Trigger | Self::Lifecycle => sandbox.accepts_creation_admission(),
            Self::SandboxProfile if sandbox.lifecycle.checkpoint_capture.is_some() => false,
            Self::SandboxProfile => match &sandbox.origin {
                super::SandboxOrigin::Lifecycle { operation_id } => {
                    sandbox.accepts_lifecycle_bootstrap(operation_id)
                }
                _ => {
                    sandbox.status == SandboxStatus::Provisioning
                        && sandbox.runtime.is_some()
                        && sandbox
                            .in_flight_operation()
                            .is_some_and(|lease| lease.phase == OpExecPhase::Executing)
                }
            },
        }
    }
}
