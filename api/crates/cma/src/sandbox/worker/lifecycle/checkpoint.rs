//! Retained-home pause eligibility.

use std::time::SystemTime;

use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::{Agent, Sandbox};

use super::super::{support::WorkerFailure, SandboxWorker};
use super::restore::retained_home_required;
use super::support::{lifecycle_lease, model_error};

impl SandboxWorker {
    pub(super) async fn confirm_retained_pause_home(
        &self,
        sandbox: Sandbox,
        now: SystemTime,
    ) -> Result<(), SandboxStoreError> {
        if !Self::uses_retained_home(&sandbox) {
            return self
                .handle_lifecycle_failure(sandbox, retained_home_required(), now)
                .await;
        }
        let stamp = rfc3339_at(now);
        let lease = lifecycle_lease(&sandbox, &self.config.holder)?;
        let mut next = sandbox.clone();
        next.complete_lifecycle_persistent_pause(&lease.holder, lease.fence, stamp.clone())
            .map_err(model_error)?;
        self.complete_sandbox_only_phase(sandbox, next, stamp).await
    }

    pub(super) fn uses_retained_home(sandbox: &Sandbox) -> bool {
        sandbox.retained_home_recovery().is_some()
    }
}

pub(super) fn require_quiet_agent(agent: &Agent) -> Result<(), WorkerFailure> {
    if agent.conversation.active_turn.is_some()
        || agent
            .conversation
            .operation
            .as_ref()
            .is_some_and(|operation| operation.blocks_dispatch())
        || agent.work.step.is_pending()
        || agent.work.lease.is_some()
        || agent.requested_stop_reason.is_some()
    {
        return Err(WorkerFailure::waiting(
            "a live agent is not quiet enough for sandbox lifecycle work",
        ));
    }
    Ok(())
}
