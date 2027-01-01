use super::SandboxWorker;

use cma_sandbox_ops::worker::lifecycle::{conversations, publish_active};
use layer2_core::sandbox::{store::SandboxStore, Agent, Sandbox, SandboxStoreError};

#[cfg(test)]
#[path = "lifecycle/conversations_tests.rs"]
mod conversations_tests;
#[path = "lifecycle/home_recovery_ports.rs"]
mod home_recovery;
#[path = "../native_pause_revive.rs"]
pub(in crate::sandbox) mod native_pause_revive;
mod pause;
pub(in crate::sandbox) mod reopen_output;
pub(in crate::sandbox) use cma_sandbox_ops::worker::lifecycle::reopen_owned;
pub(in crate::sandbox) mod support {
    pub(in crate::sandbox) use cma_sandbox_ops::worker::lifecycle::{
        reopen_publication::retained_reopen_agent_mutations,
        support::{
            model_error, retained_phase_b_error, retained_scope_error, retained_store_error,
            RetainedEffectError,
        },
    };
}
#[path = "lifecycle/unpublished_recovery_ports.rs"]
mod unpublished_recovery;

pub(in crate::sandbox) use cma_sandbox_ops::worker::lifecycle::conversations::DispatchedRetainedReopen;

impl SandboxWorker {
    // formal: core — Read the same Store roster for this Sandbox. | cma_sandbox_ops::worker::lifecycle::support::lifecycle_agents
    async fn lifecycle_agents(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Vec<Agent>, SandboxStoreError> {
        let store = self.dependencies.store.as_ref();
        let sandbox_id = &sandbox.id;
        cma_sandbox_ops::worker::lifecycle::support::lifecycle_agents(sandbox, |page| async move {
            store.sandbox_agents(sandbox_id, &page).await
        })
        .await
    }

    // formal: core — Read and compare the current lifecycle state from the same Store. | cma_sandbox_ops::worker::lifecycle::support::lifecycle_state_matches
    async fn lifecycle_state_matches(
        &self,
        expected: &Sandbox,
    ) -> Result<bool, SandboxStoreError> {
        cma_sandbox_ops::worker::lifecycle::support::lifecycle_state_matches(
            expected,
            SandboxStore::get_sandbox(self.dependencies.store.as_ref(), &expected.id),
        )
        .await
    }
}
