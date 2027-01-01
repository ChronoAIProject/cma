//! Bind restricted recovery to the existing CMA registry and its private writer.
use std::sync::Arc;

use cma_sandbox_ops::agent_worker::capacity_runtime::{
    RecoveryRegistry, RecoveryRegistryWrite, RestrictedRecoveryRuntime,
};
use layer2_core::sandbox::{agent_capacity_recovery::state::RecoveryTarget, AgentUpdateRecorder};
use layer3_adapter::SandboxAdapter;

use crate::sandbox::live_agents::{
    LiveAgentAttachment, LiveAgentRegistry, LiveAgentRegistryError, LiveAgentTarget,
};

pub(super) struct CapacityRecoveryRegistry(Arc<LiveAgentRegistry>);

impl RecoveryRegistry for CapacityRecoveryRegistry {
    // formal: blocked — Observe the original registry target and writer fence. | CMA live registry | recovery_completed_step | sandbox::live_agents::capacity::tests::only_exact_live_published_attachment_is_observed_without_promoting_staged_state
    fn active(&self, target: &RecoveryTarget, fence: u64) -> bool {
        self.0.recovery_attachment_is_active(
            &LiveAgentTarget {
                agent_id: target.agent_id.clone(),
                conversation_id: target.conversation_id.clone(),
                runtime_generation: target.conversation_generation,
            },
            fence,
        )
    }

    type Staged = LiveAgentAttachment;
    type Error = LiveAgentRegistryError;

    // formal: no decision — Forward the original recovery attachment fields to the CMA registry.
    fn stage(&self, write: RecoveryRegistryWrite) -> Result<Self::Staged, Self::Error> {
        self.0.attach(
            write.agent_id,
            write.conversation_id,
            write.conversation_generation,
            write.fence,
            write.capabilities,
            write.input,
            write.updates,
            write.recorder,
        )
    }

    // formal: no decision — Publish the same staged attachment through the CMA registry.
    fn publish(&self, staged: &Self::Staged) -> Result<(), Self::Error> {
        self.0.publish_and_activate(staged)
    }

    // formal: no decision — Pass the same staged attachment to the CMA rollback.
    fn rollback(&self, staged: &Self::Staged) {
        self.0.rollback(staged);
    }
}

// formal: no decision — Bind the original adapter, registry and update recorder.
pub(super) fn runtime(
    adapter: Arc<dyn SandboxAdapter>,
    registry: Arc<LiveAgentRegistry>,
    recorder: Arc<dyn AgentUpdateRecorder>,
) -> RestrictedRecoveryRuntime<CapacityRecoveryRegistry> {
    RestrictedRecoveryRuntime::new(adapter, CapacityRecoveryRegistry(registry), recorder)
}
