//! Lend the core store's Stop closures the readers of this store.
use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
pub(super) use cma_core_store::agent_stop_runtime::{
    capture_pause_proof_for_revive, carry::ReviveClosureEvidence, historical_relay_binding,
    qualify_restart_runtime, FIELD, PAUSE_PROOF,
};
use cma_core_store::agent_stop_runtime::{
    carry::{self, ClosureReaders},
    repair,
};
use layer2_core::sandbox::store::{AgentStopReceipt, SandboxStoreError};
use layer2_core::sandbox::{Agent, Sandbox};
use mongodb::bson::Document;

use super::agent_control_receipt::stop_parts;
use super::agent_log_segments::transaction_scope::TransactionScope;
use super::agents::read_agent;
use super::sandbox_mongo::MongoSandboxStore;
use super::sandbox_transactions::ApplyError;

const READERS: ClosureReaders<DurableAgentControlReceipt> = ClosureReaders {
    agent: read_agent,
    stop: stop_parts,
};

impl MongoSandboxStore {
    pub(super) async fn restore_rollback_closure(
        &self,
        row: &mut Document,
        agent: &Agent,
        sandbox: &Sandbox,
        stop: &AgentStopReceipt,
        scope: Option<&mut TransactionScope<'_>>,
    ) -> Result<bool, SandboxStoreError> {
        repair::restore_rollback_closure(self.core(), row, agent, sandbox, stop, scope).await
    }

    pub(super) async fn carry_owner_stop_closure(
        &self,
        scope: &mut TransactionScope<'_>,
        current: &Sandbox,
        next: &Sandbox,
        reopen_slots: &std::collections::BTreeSet<layer2_core::AgentId>,
        evidence: ReviveClosureEvidence<'_>,
    ) -> Result<(), ApplyError> {
        let core = self.core();
        carry::carry_owner_stop_closure(
            core,
            &READERS,
            scope,
            current,
            next,
            reopen_slots,
            evidence,
        )
        .await
    }
}
