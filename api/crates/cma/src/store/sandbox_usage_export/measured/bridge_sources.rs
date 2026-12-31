use super::{super::capture::resource_snapshot, *};
use crate::store::{transaction_scope as tx, usage_reports::ReportingStore};
use cma_usage::measured_bridge_storage::{self, BridgeError, BridgeSource};
use layer2_core::{
    sandbox::Sandbox,
    sandbox_metrics::{Binding, MetricsError},
};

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
            resource: resource_snapshot(parent),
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
