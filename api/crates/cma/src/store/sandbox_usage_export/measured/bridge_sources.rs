use super::*;
use crate::store::{transaction_scope as tx, usage_reports::ReportingStore};
use cma_usage::measured_bridge_storage::{
    self, BridgeError, BridgeResource, BridgeResourceRecord, BridgeSource,
};
use layer2_core::{
    sandbox::Sandbox,
    sandbox_metrics::{Binding, MetricsError},
};

impl BridgeResourceRecord for ResourceSnapshot {
    // formal: no decision — Borrow the exact runtime and home fields from the persisted resource.
    fn bridge_fields(&self) -> BridgeResource<'_> {
        BridgeResource {
            runtime_id: self.runtime_id.as_ref(),
            runtime_generation: self.runtime_generation,
            home_id: self.home_id.as_ref(),
            home_generation: self.home_generation.as_ref(),
        }
    }
}

// formal: core — Supply the same MongoDB transaction and retained resource decoder. | measured_bridge_plan::bridge_parent_allows | measured_bridge_plan::bridge_start
pub(crate) async fn retain_binding_bridge(
    store: &ReportingStore,
    session: &mut ClientSession,
    binding: &Binding,
    parent: &Sandbox,
    at: u64,
) -> tx::Result<()> {
    measured_bridge_storage::retain_binding_bridge(
        &store.collection(INVENTORY),
        session,
        binding,
        BridgeSource {
            sandbox: parent.id.as_str(),
            owner: parent.owner.as_str(),
            resource: ResourceSnapshot::from_sandbox(parent),
        },
        at,
        |row| decode(row).map_err(|_| BridgeError::Unavailable),
    )
    .await
    .map_err(|error| match error {
        BridgeError::Driver(error) => tx::mongo(error),
        BridgeError::Unavailable => tx::domain(MetricsError::Unavailable),
    })
}
