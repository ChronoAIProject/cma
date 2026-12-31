//! Payer admission on the existing transaction scope.

use super::TransactionScope;
use crate::store::MongoSandboxStore;
use cma_core_store::credit_standing::{CreditObservation, CreditPreflight, CreditStopTarget};
use layer2_core::sandbox::{store::SandboxStoreError, Sandbox};
use layer2_core::SubjectId;

impl TransactionScope<'_> {
    // formal: blocked — Conditionally fence the fresh restriction on the caller's transaction. | async trait | Delegate the standing comparison and write to the installed owner port. | credit_adapter_does_not_fence_a_stop_after_a_newer_yes_commits
    pub(in crate::store) async fn fence_owner_credit_stop(
        &mut self,
        store: &MongoSandboxStore,
        payer: &SubjectId,
        observation: CreditObservation,
        target: &CreditStopTarget,
        now_ms: u64,
    ) -> mongodb::error::Result<bool> {
        let Some(standing) = store.credit_standing() else {
            return Ok(false);
        };
        standing
            .fence_credit_stop_in_session(self.session(), payer, observation, target, now_ms)
            .await
    }

    // formal: blocked — Verify the episode's settled drain receipts on the original transaction. | MongoDB driver | Delegate to the original targeted-control cutoff reader. | credit_pause_verifies_exact_settled_interrupt
    pub(in crate::store) async fn verify_credit_episode_controls(
        &mut self,
        store: &MongoSandboxStore,
        payer: &SubjectId,
        sandbox_key: &str,
        settled: &[crate::store::credit_stop::CreditInterruptReceipt],
    ) -> Result<bool, crate::store::agent_commands::ApplyError> {
        crate::store::agent_commands::targeted_control::verify_credit_episode(
            store,
            self.session(),
            payer,
            sandbox_key,
            settled,
        )
        .await
    }

    pub(in crate::store) async fn check_fresh_runtime_credit(
        &mut self,
        store: &MongoSandboxStore,
        parent: &Sandbox,
        preflight: Option<&CreditPreflight>,
    ) -> mongodb::error::Result<Result<(), SandboxStoreError>> {
        store
            .check_fresh_runtime_credit(self.session(), parent, preflight)
            .await
    }

    pub(in crate::store) async fn check_parent_credit(
        &mut self,
        store: &MongoSandboxStore,
        parent: &Sandbox,
        preflight: Option<&CreditPreflight>,
    ) -> mongodb::error::Result<Result<(), SandboxStoreError>> {
        store
            .check_parent_credit(self.session(), parent, preflight)
            .await
    }
}
