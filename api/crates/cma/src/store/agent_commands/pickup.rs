use layer2_core::sandbox::agent_io::{CommandLedgerError, ScheduledAgentCommand};

use cma_core_store::command_interrupt_pickup as core;

use super::{reconcile_park, targeted_control, MongoSandboxStore};
use crate::store::sandbox_mongo::DOCUMENT_SCHEMA_VERSION;

pub use core::pending_interrupt_index;

pub(crate) use core::ControlCursor;

impl MongoSandboxStore {
    // formal: core — Supply the existing clock, lane schema, and checked cancellation decoder. | command_interrupt_pickup::rules::evidence
    pub(crate) async fn pending_interrupts(
        &self,
        owners: Option<Vec<String>>,
        after: Option<ControlCursor>,
        limit: u16,
    ) -> Result<(Vec<ScheduledAgentCommand>, Option<ControlCursor>), CommandLedgerError> {
        core::pending_interrupts(
            core::PickupSource {
                commands: &self.agent_commands,
                lane_collection: self.agent_command_orders.name(),
                schema_version: DOCUMENT_SCHEMA_VERSION,
            },
            core::PickupQuery {
                owners,
                after,
                limit,
                deadline: crate::worker_supervision::DISCOVERY_DEADLINE,
            },
            layer2_core::now_rfc3339,
            reconcile_park::blocks_discovery,
            |row| async move {
                targeted_control::read_checked_command(self, &row)
                    .await
                    .ok()
            },
        )
        .await
    }
}
