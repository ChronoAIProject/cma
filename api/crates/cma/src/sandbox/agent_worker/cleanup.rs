use std::time::SystemTime;

use layer2_core::sandbox::{store::SandboxStoreError, Agent};

use super::{support::WorkerFailure, AgentWorker};

#[path = "cleanup_process.rs"]
mod process;
#[path = "cleanup_retired.rs"]
mod retired;
pub(super) use retired::CleanupPreflightError;

impl AgentWorker {
    pub(super) async fn invalid_cleanup(
        &self,
        agent: Agent,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        self.handle_failure(agent, invalid_cleanup_failure(), now)
            .await
    }
}

fn invalid_cleanup_failure() -> WorkerFailure {
    WorkerFailure::retryable(
        "agent_cleanup_state_invalid",
        "agent cleanup state does not match its durable work step",
    )
}
