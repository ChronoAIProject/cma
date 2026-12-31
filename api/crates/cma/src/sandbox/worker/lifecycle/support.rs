use layer2_core::sandbox::{store::SandboxStore, Agent, Sandbox, SandboxStoreError};

use super::super::SandboxWorker;
use cma_sandbox_ops::worker::lifecycle::support;

pub(in crate::sandbox) use cma_sandbox_ops::worker::lifecycle::reopen_publication::retained_reopen_agent_mutations;
pub(in crate::sandbox) use support::{
    model_error, retained_phase_b_error, retained_scope_error, retained_store_error,
    RetainedEffectError,
};

impl SandboxWorker {
    // formal: core — Read the same Store roster for this Sandbox. | cma_sandbox_ops::worker::lifecycle::support::lifecycle_agents
    pub(super) async fn lifecycle_agents(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Vec<Agent>, SandboxStoreError> {
        let store = self.dependencies.store.as_ref();
        let sandbox_id = &sandbox.id;
        support::lifecycle_agents(sandbox, |page| async move {
            store.sandbox_agents(sandbox_id, &page).await
        })
        .await
    }

    // formal: core — Read and compare the current lifecycle state from the same Store. | cma_sandbox_ops::worker::lifecycle::support::lifecycle_state_matches
    pub(super) async fn lifecycle_state_matches(
        &self,
        expected: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        support::lifecycle_state_matches(
            expected,
            SandboxStore::get_sandbox(self.dependencies.store.as_ref(), &expected.id),
        )
        .await
    }
}
