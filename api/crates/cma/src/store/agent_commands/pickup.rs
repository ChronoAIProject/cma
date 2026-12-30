//! Read-only pickup. The worker claims the exact row by revision at dispatch.
use super::MongoSandboxStore;
use cma_core_store::agent_commands::pickup::ControlCursor;
use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::agent_io::{CommandLedgerError, InterruptPickup, ScheduledAgentCommand},
    AgentId,
};

pub(in crate::store) use cma_core_store::agent_commands::pickup::pending_interrupt_index;

impl MongoSandboxStore {
    pub(crate) async fn pending_interrupts(
        &self,
        owners: Option<Vec<String>>,
        after: Option<ControlCursor>,
        limit: u16,
    ) -> Result<(Vec<ScheduledAgentCommand>, Option<ControlCursor>), CommandLedgerError> {
        if owners.as_ref().is_some_and(Vec::is_empty) {
            return Ok((Vec::new(), None));
        }
        let now = layer2_core::now_rfc3339();
        let mut rows = self
            .core()
            .pending_interrupt_rows(
                owners,
                after,
                limit,
                &now,
                crate::worker_supervision::DISCOVERY_DEADLINE,
            )
            .await?;
        let mut items = Vec::new();
        let mut next = None;
        while let Some(row) = rows
            .try_next()
            .await
            .map_err(|_| CommandLedgerError::Unavailable)?
        {
            let field = |key| {
                row.get_str(key)
                    .map(str::to_owned)
                    .map_err(|_| CommandLedgerError::Corrupt)
            };
            let id = field("_id")?;
            let agent_id = field("agent_id")?;
            let lane = row
                .get_document("lane")
                .ok()
                .and_then(|lane| super::lane_records::read(lane, &agent_id).ok());
            if items.len() + 1 == usize::from(limit) {
                next = Some((field("queue_deadline")?, id.clone()));
            }
            items.push(ScheduledAgentCommand {
                id: AgentCommandId(id),
                turn_wait_agent: Some(AgentId(agent_id)),
                interrupt: true,
                // A malformed row must not hide later controls. Fall back to
                // the ordinary checked read for that one identity.
                pending_interrupt: super::targeted_control::read_checked_command(self, &row)
                    .await
                    .ok()
                    .zip(lane)
                    .map(|(command, lane)| Box::new(InterruptPickup { command, lane })),
                dispatched: false,
                reconcile_current: false,
                streaming_progress: false,
            });
        }
        Ok((items, next))
    }
}
