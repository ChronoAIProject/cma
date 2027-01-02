//! Start Usage allocation maintenance with the live application store.
use super::MetricsWorkers;

impl MetricsWorkers {
    // formal: blocked — Run the Tokio loop with the application reporting store and Usage's proved allocation_maintenance_schedule. | deadline_and_success_each_leave_a_full_idle_interval
    pub(super) async fn maintain_allocation_history(&self) {
        cma_usage::allocation_maintenance::maintain_allocation_history(|lane| {
            self.store.maintain_allocation_buckets(
                self.store.view_policy.allocation_rollups_enabled,
                lane,
            )
        })
        .await;
    }
}
