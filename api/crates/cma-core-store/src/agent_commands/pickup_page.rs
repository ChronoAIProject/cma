//! Read-only pickup. The worker claims the exact row by revision at dispatch.
use std::{future::Future, time::Duration};

use super::pickup::{rules, ControlCursor};
use crate::CoreStore;
use futures_util::TryStreamExt;
use layer2_core::{
    ids::AgentCommandId,
    sandbox::agent_io::{
        AdmittedAgentCommand, CommandLedgerError, InterruptPickup, ScheduledAgentCommand,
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
    // formal: core — Keep the owner scope, exact cursor position and checked evidence on discovery. | MongoDB BSON | Apply writes_cursor before reading the deadline and preserve each checked candidate or its fallback key. | agent_commands::pickup::rules::permits_discovery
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
            let lane = row
                .get_document("lane")
                .ok()
                .and_then(|lane| super::lane_records::read(lane, &agent_id).ok());
            if rules::writes_cursor(items.len(), limit) {
                next = Some((field("queue_deadline")?, id.clone()));
            }
            items.push(ScheduledAgentCommand {
                id: AgentCommandId(id),
                turn_wait_agent: Some(AgentId(agent_id)),
                interrupt: true,
                // A malformed row must not hide later controls. Fall back to
                // the ordinary checked read for that one identity.
                pending_interrupt: evidence
                    .read_checked_command(&row)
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
