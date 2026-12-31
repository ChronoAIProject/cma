//! Supply the current placement, policies, and stores to the Ops maintenance sweep.

use super::super::ReconciliationStore;
use super::{SandboxReconciler, ShardView, Sweep};
use cma_sandbox_ops::reconciliation_maintenance::MaintenancePorts;
use layer2_core::{sandbox::store::SandboxStoreError, SandboxId};
use std::sync::Arc;
use std::time::SystemTime;

impl SandboxReconciler {
    #[cfg(test)]
    // formal: core — Pass original stores and fresh placement to the Ops runtime update driver. | cma_sandbox_ops::reconciliation_maintenance::MaintenancePorts::reconcile_runtime_update
    pub(super) async fn reconcile_runtime_update(
        &self,
        id: &SandboxId,
        now: SystemTime,
    ) -> Result<bool, SandboxStoreError> {
        let check_current = |id: &SandboxId| self.check_current_sandbox(id);
        let current_placement = || self.current_placement();
        self.maintenance_ports(&check_current, &current_placement)
            .reconcile_runtime_update(id, now)
            .await
    }

    // formal: no decision — Bind the original effect owners and the placement callbacks.
    fn maintenance_ports<'a>(
        &'a self,
        check_current: &'a (dyn Fn(&SandboxId) -> Result<(), SandboxStoreError> + Sync),
        current_placement: &'a (dyn Fn() -> Option<Arc<ShardView>> + Sync),
    ) -> MaintenancePorts<'a, dyn ReconciliationStore, Arc<ShardView>> {
        MaintenancePorts {
            store: self.store.as_ref(),
            policy: self.policy.as_ref(),
            binding_holds: self.binding_holds.as_ref(),
            profile_agents: self.profile_agents.as_deref(),
            platform_schedule: &self.platform_schedule,
            platform_spend: self.platform_spend.as_deref(),
            check_current,
            current_placement,
            work_scope: |view| view.work_scope(),
        }
    }
}

impl Sweep {
    // formal: core — Pass the current sweep state and scope to the Ops maintenance driver. | cma_sandbox_ops::reconciliation_maintenance::MaintenanceProgress::step
    pub(super) async fn step_maintenance(
        &mut self,
        reconciler: &SandboxReconciler,
        now: SystemTime,
        view: Option<&ShardView>,
    ) -> Result<u64, SandboxStoreError> {
        let check_current = |id: &SandboxId| reconciler.check_current_sandbox(id);
        let current_placement = || reconciler.current_placement();
        let ports = reconciler.maintenance_ports(&check_current, &current_placement);
        self.maintenance
            .step(
                &mut self.phase,
                &ports,
                now,
                view.and_then(ShardView::work_scope),
            )
            .await
    }
}
