//! Read-only pickup. The worker claims the exact row by revision at dispatch.
use std::{future::Future, time::Duration};

use super::pickup::{rules, ControlCursor};
use crate::retained_agent_reads::observed_interrupt_lane;
use crate::stored_value::{document, StoredNull};
use crate::CoreStore;
use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::agent_io::{
        AdmittedAgentCommand, CommandLane, CommandLedgerError, InterruptPickup,
        ScheduledAgentCommand,
    },
    AgentId,
};

use mongodb::bson::Document;

/// Retained cancellation evidence is read by the command owner.
pub trait InterruptEvidence: Sync {
    fn read_checked_command<'a>(
        &'a self,
        row: &'a Document,
    ) -> impl Future<Output = Result<AdmittedAgentCommand, CommandLedgerError>> + Send + 'a;
}

impl CoreStore {
    // formal: core — Keep the owner scope, exact cursor position and checked evidence on discovery. | MongoDB BSON | Use the exact full-page cursor and keep the scheduled ID when checked_pair supplies no evidence. | retained_agent_reads::observed_interrupt_lane
    pub async fn pending_interrupt_page(
        &self,
        owners: Option<Vec<String>>,
        after: Option<ControlCursor>,
        limit: u16,
        discovery_deadline: Duration,
        evidence: &impl InterruptEvidence,
    ) -> Result<(Vec<ScheduledAgentCommand>, Option<ControlCursor>), CommandLedgerError> {
        if !rules::permits_discovery(owners.as_ref().map(Vec::len)) {
            return Ok((Vec::new(), None));
        }
        let now = layer2_core::now_rfc3339();
        let mut rows = self
            .pending_interrupt_rows(owners, after, limit, &now, discovery_deadline)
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
            let lane = read_pickup_lane(&row, &agent_id)?;
            if rules::writes_cursor(items.len(), limit) {
                next = Some((field("queue_deadline")?, id.clone()));
            }
            items.push(ScheduledAgentCommand {
                id: AgentCommandId(id),
                turn_wait_agent: Some(AgentId(agent_id)),
                interrupt: true,
                // A missing lane or a declined checked pair keeps the
                // scheduled identity for the ordinary checked read.
                pending_interrupt: rules::checked_pair(
                    evidence.read_checked_command(&row).await,
                    lane,
                )
                .map(|(command, lane)| Box::new(InterruptPickup { command, lane })),
                dispatched: false,
                reconcile_current: false,
                streaming_progress: false,
            });
        }
        Ok((items, next))
    }
}

// formal: core — Decode only a present lane document and refuse an unreadable lookup value. | BSON | The decoder error passes on unchanged. | retained_agent_reads::observed_interrupt_lane
fn read_pickup_lane(
    row: &Document,
    agent_id: &str,
) -> Result<Option<Result<CommandLane, CommandLedgerError>>, CommandLedgerError> {
    observed_interrupt_lane(document(row.get("lane"), StoredNull::IsMalformed), |lane| {
        super::lane_records::read(lane, agent_id)
    })
    .map_err(|()| CommandLedgerError::Corrupt)
}

#[cfg(test)]
mod lane_read_tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn malformed_pickup_lane_refuses_without_the_ordinary_checked_read() {
        assert!(matches!(
            read_pickup_lane(&doc! { "lane": "not a lane" }, "agent"),
            Err(CommandLedgerError::Corrupt)
        ));
        assert!(read_pickup_lane(&doc! {}, "agent").unwrap().is_none());
        assert!(matches!(
            read_pickup_lane(&doc! { "lane": {} }, "agent"),
            Ok(Some(Err(CommandLedgerError::Corrupt)))
        ));
    }
}
