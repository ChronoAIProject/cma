//! Read the application's retained Sandbox record for Usage report hydration.
use super::{inventory::Inventory, ReportingStore};
use cma_usage::{
    report_lifecycle::LifecycleRead,
    report_lifecycle_rules::{inventory_status, LiveStatus, ReportStatusClass},
    sandbox_metrics::Row,
};
use layer2_core::sandbox::runtime_update_parked;

// formal: blocked — Project the decoded MongoDB Sandbox and the existing Duration-based operation clock into Usage's proved inventory_status with both original owners. | parked_runtime_updates_classify_sort_persist_without_lifecycle_and_hydrate_live
pub(crate) fn inventory_report_status(item: &Inventory) -> ReportStatusClass {
    let live = item.sandbox.as_ref().map(|sandbox| LiveStatus {
        owner: sandbox.owner.as_str(),
        status: sandbox.status.name(),
        parked: runtime_update_parked(sandbox),
    });
    inventory_status(
        item.state.owner.as_str(),
        &item.state.status,
        item.sandbox_quarantined,
        live,
    )
}

impl ReportingStore {
    // formal: blocked — Supply the application timer and the original MongoDB Sandbox decoder to Usage's proved hydration_source. | parked_runtime_updates_classify_sort_persist_without_lifecycle_and_hydrate_live
    pub(super) async fn hydrate_lifecycles(&self, rows: &mut [Row]) {
        self.persistence
            .hydrate_report_lifecycles(
                rows,
                || self.time_read("report_lifecycle"),
                super::super::sandbox_quarantine::FIELD,
                |document| {
                    let sandbox = super::super::sandboxes::read_sandbox(document).ok()?;
                    Some(LifecycleRead {
                        id: sandbox.id.to_string(),
                        owner: sandbox.owner.as_str().to_owned(),
                        status: sandbox.status.name(),
                        operation: sandbox.in_flight_operation().map(|op| op.op_kind),
                        parked: runtime_update_parked(&sandbox),
                    })
                },
            )
            .await;
    }
}
