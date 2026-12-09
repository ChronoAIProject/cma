use super::*;

impl MongoSandboxStore {
    pub(crate) fn install_sandbox_admission_routing(
        &self,
        routing: DispatchRouting,
    ) -> Result<(), &'static str> {
        self.sandbox_admission_routing
            .set(routing)
            .map_err(|_| "Sandbox admission routing is already installed")
    }

    pub(crate) fn sandbox_admission_routing(&self) -> Option<&DispatchRouting> {
        self.sandbox_admission_routing.get()
    }

    pub(crate) fn install_post_commit_wake(
        &self,
        wake: crate::agent_manager::relay::WakeAfterCommit,
    ) -> Result<(), &'static str> {
        self.sandbox_post_commit_wake
            .set(wake)
            .map_err(|_| "Sandbox post-commit wake is already installed")
    }

    pub(crate) fn notify_sandbox_admitted(&self, sandbox_id: &layer2_core::SandboxId) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.committed(sandbox_id, crate::agent_manager::relay::WorkKind::Sandbox);
        } else {
            self.sandbox_admitted.notify_one();
        }
    }

    pub(crate) fn notify_workspace_admitted(&self, sandbox_id: &layer2_core::SandboxId) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.committed(sandbox_id, crate::agent_manager::relay::WorkKind::Workspace);
        }
    }

    pub(crate) fn notify_agent_admitted(&self, sandbox_id: &layer2_core::SandboxId) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.committed(sandbox_id, crate::agent_manager::relay::WorkKind::Agent);
        } else {
            self.agent_admitted.notify_one();
        }
    }

    pub(crate) fn notify_outbox_committed(&self, sandbox_id: &layer2_core::SandboxId) {
        if let Some(wake) = self.sandbox_post_commit_wake.get() {
            wake.outbox_committed(sandbox_id.as_str());
        }
    }

    #[cfg(test)]
    pub(crate) fn install_sandbox_admission_routing_fixture(&self) -> Result<(), &'static str> {
        self.install_sandbox_admission_routing(DispatchRouting::fixture())
    }
}
