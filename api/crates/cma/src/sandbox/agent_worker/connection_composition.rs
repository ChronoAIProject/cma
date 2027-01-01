use std::sync::{Arc, Weak};
use std::time::SystemTime;

use cma_operation_runner::{ownership::OwnerIdentity, receiver::startup_receiver_owner_matches};
use cma_sandbox_ops::agent_worker::{
    prepared_connection::PreparedConnectionTarget,
    prepared_ready::attach_prepared_ready,
    startup_discovery_rules::startup_discovery_scope_present,
};
use layer2_core::agent_ownership::{execution_authority, WorkScope};
use layer2_core::sandbox::store::{AgentStartupReady, SandboxStoreError};
use layer2_core::SandboxId;

use super::attempt::scoped_store_unavailable;
use super::prepared_connection_ports::PreparedReadyEffects;
use super::support::effects::{AgentOperationClaim, ScopedAgentConnections};
use super::{AgentWorker, ConnectionSweep};
use crate::sandbox::live_agents::LiveAgentTarget;
use crate::sandbox::worker::native_create::PreparedCreateReceipt;
use crate::store::MongoSandboxStore;

impl AgentWorker {
    // formal: blocked — Preserve empty-scope success before the installed reconciliation port. | reconciliation port and placement scope | startup_discovery_scope_present
    pub(crate) async fn reconcile_connections_in(
        &self,
        now: SystemTime,
        scope: &WorkScope<'_>,
    ) -> Result<usize, SandboxStoreError> {
        if !startup_discovery_scope_present(scope.buckets) {
            return Ok(0);
        }
        self.scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?
            .effects
            .connections
            .reconcile_in(scope, now)
            .await
    }

    // formal: blocked — Reset the original sweep when its placement scope is empty. | reconciliation port and placement scope | startup_discovery_scope_present
    pub(crate) async fn reconcile_connection_slice_in(
        &self,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
        scope: &WorkScope<'_>,
    ) -> Result<bool, SandboxStoreError> {
        if !startup_discovery_scope_present(scope.buckets) {
            *sweep = ConnectionSweep::default();
            return Ok(true);
        }
        self.scoped_operations
            .get()
            .ok_or_else(scoped_store_unavailable)?
            .effects
            .connections
            .reconcile_slice_in(scope, now, sweep)
            .await
    }
}

struct ScopedConnections {
    worker: Weak<AgentWorker>,
    store: Arc<MongoSandboxStore>,
}

impl AgentWorker {
    // formal: no decision — Retain the existing weak Worker and shared Store for composition.
    pub(crate) fn scoped_connections(
        self: &Arc<Self>,
        store: Arc<MongoSandboxStore>,
    ) -> Arc<dyn ScopedAgentConnections> {
        Arc::new(ScopedConnections {
            worker: Arc::downgrade(self),
            store,
        })
    }

    // formal: core — Compose the confirmed receipt generation and reserved roster. | cma_sandbox_ops::agent_worker::prepared_connection::prepared_ready_targets
    pub(in crate::sandbox) fn prepared_ready_targets(
        receipt: &PreparedCreateReceipt,
        runtime_generation: u64,
    ) -> Vec<PreparedConnectionTarget> {
        cma_sandbox_ops::agent_worker::prepared_connection::prepared_ready_targets(
            &receipt.lineage.reserved.workspaces,
            receipt.resources.receipt.conversation_id.0.as_ref(),
            runtime_generation,
        )
    }

    // formal: blocked — Forward the original coordinator and Sandbox notification to the prepared Ready driver. | ownership coordinator and Store | prepared_connection::prepared_ready_wakes_after_confirmed_ownership
    pub(in crate::sandbox) async fn attach_prepared_ready(
        &self,
        store: &MongoSandboxStore,
        sandbox_id: &SandboxId,
        targets: &[PreparedConnectionTarget],
    ) {
        attach_prepared_ready(
            &PreparedReadyEffects { worker: self, store },
            self.config.ownership.as_deref(),
            sandbox_id,
            targets,
        ).await;
    }
}

#[async_trait::async_trait]
impl ScopedAgentConnections for ScopedConnections {
    // formal: blocked — Upgrade the Worker before running its Store reconciliation. | weak Worker and MongoDB
    async fn reconcile_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
    ) -> Result<usize, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker
            .reconcile_scoped_connections(self.store.as_ref(), scope, now)
            .await
    }

    // formal: blocked — Upgrade the Worker before running its Store reconciliation slice. | weak Worker and MongoDB
    async fn reconcile_slice_in(
        &self,
        scope: &WorkScope<'_>,
        now: SystemTime,
        sweep: &mut ConnectionSweep,
    ) -> Result<bool, SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        worker
            .reconcile_scoped_connection_slice(self.store.as_ref(), scope, now, sweep)
            .await
    }

    // formal: blocked — Read the task-local owner and keep attach before the original first-command wake. | live ownership and Store | startup_receiver_owner_matches
    async fn attach_ready(
        &self,
        claim: &AgentOperationClaim,
        receipt: &AgentStartupReady,
    ) -> Result<(), SandboxStoreError> {
        let worker = self.worker.upgrade().ok_or(SandboxStoreError::Conflict)?;
        let startup = claim
            .startup
            .as_deref()
            .ok_or(SandboxStoreError::Conflict)?;
        let authority = execution_authority()
            .filter(|authority| {
                if !startup_receiver_owner_matches(
                    OwnerIdentity {
                        agent_id: authority.token.agent_id.as_str(),
                        instance_id: &authority.token.instance_id,
                        epoch: authority.token.epoch,
                        protocol: authority.token.protocol,
                    },
                    receipt.agent_id.as_str(),
                    startup.receiver_epoch,
                ) {
                    return false;
                }
                authority.is_current()
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let target = LiveAgentTarget {
            agent_id: receipt.agent_id.clone(),
            conversation_id: receipt.conversation_id.clone(),
            runtime_generation: receipt.runtime_generation,
        };
        worker
            .attach_runtime_witness(
                self.store.as_ref(),
                &authority,
                &target,
                &startup.sandbox.id,
                Some((startup, receipt)),
            )
            .await?;
        if startup.first_command.is_some() {
            worker.wake_command_scheduler(&receipt.agent_id);
        }
        Ok(())
    }
}
