use super::*;
use cma_sandbox_ops::{
    agent_lifecycle_policy::TaskExperienceRequest,
    agent_lifecycle_task_policy::account_task_policy_admits,
};
use layer2_core::sandbox::task_experience::TaskExperiencePolicy;

impl InlineAgentLifecycle {
    /// Share the process's released-default authority for machine images.
    pub(crate) fn with_released_runtime(
        self: Arc<Self>,
        released: Arc<dyn layer3_adapter::ReleasedRuntimeSource>,
    ) -> Arc<Self> {
        self.released
            .set(released)
            .expect("released runtime is configured once before use");
        self
    }

    pub(crate) fn with_task_experience(
        self: Arc<Self>,
        policy: Arc<TaskExperiencePolicy>,
    ) -> Arc<Self> {
        self.task_experience
            .set(policy)
            .expect("lifecycle policy is configured once before use");
        self
    }

    pub(super) fn require_task_experience(
        &self,
        caller: &Caller,
        request: &AgentLifecycleCreateRequest,
    ) -> Result<(), AgentLifecycleProvisioningError> {
        let flags = TaskExperienceRequest {
            initial_message: request.initial_message.is_some(),
            title_mode: request.title_mode.is_some(),
            desktop: request.desktop,
            machine_included: request.machine_included,
        };
        if !account_task_policy_admits(
            self.task_experience.get().map(Arc::as_ref),
            &caller.subject,
            flags,
        ) {
            return Err(AgentLifecycleProvisioningError::Forbidden);
        }
        Ok(())
    }
}
