use super::*;
use crate::sandbox::store::{Page, PageRequest};
use std::collections::BTreeSet;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct ScheduledAgentCommand {
    pub id: crate::ids::AgentCommandId,
    pub interrupt: bool,
    pub turn_wait_agent: Option<crate::AgentId>,
    pub dispatched: bool,
    pub reconcile_current: bool,
}

pub struct CommandDiscovery {
    pub page: Page<ScheduledAgentCommand>,
    pub heads_failed: bool,
}

fn pending_interrupt(command: &AdmittedAgentCommand) -> bool {
    command.work.dispatch.is_none() && command.receipt.envelope.command == AgentCommand::Interrupt
}

impl AgentCommandWorker {
    /// Head reads are optional scheduling hints. Unavailable hints must not
    /// prevent the authoritative reconciliation from making progress.
    pub async fn discover_scheduled(
        &self,
        request: &PageRequest,
    ) -> Result<CommandDiscovery, CommandLedgerError> {
        self.discover_scheduled_page(request, false).await
    }

    pub async fn discover_scheduled_page(
        &self,
        request: &PageRequest,
        interrupts_only: bool,
    ) -> Result<CommandDiscovery, CommandLedgerError> {
        if usize::from(request.limit) > MAX_COMMAND_RECONCILE_HEADS {
            return Err(CommandLedgerError::Invalid);
        }
        let mut page = self.discover(request).await?;
        if interrupts_only {
            // Keep the scanned ledger cursor, including on sparse pages.
            page.items.retain(pending_interrupt);
        }
        let ids: Vec<_> = page
            .items
            .iter()
            .filter_map(|command| command.work.dispatch.as_ref())
            .map(|dispatch| dispatch.claim.agent_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut heads_failed = false;
        let heads = if self.dispatched_recheck_delay.is_zero() || ids.is_empty() {
            Vec::new()
        } else {
            match tokio::time::timeout(
                Duration::from_secs(1),
                self.store.command_reconcile_heads(&ids),
            )
            .await
            {
                Ok(Ok(heads)) => heads,
                result => {
                    heads_failed = true;
                    tracing::warn!(
                        timed_out = result.is_err(),
                        "Command reconciliation heads unavailable; using complete evidence"
                    );
                    Vec::new()
                }
            }
        };
        let page = Page {
            items: page
                .items
                .into_iter()
                .map(|command| ScheduledAgentCommand {
                    interrupt: pending_interrupt(&command),
                    turn_wait_agent: (command.work.dispatch.is_none()
                        && (command.receipt.envelope.is_interactive_followup()
                            || command.receipt.envelope.is_first_message()
                            || command.receipt.envelope.command == AgentCommand::Interrupt))
                        .then(|| command.receipt.envelope.agent_id.clone()),
                    reconcile_current: heads
                        .iter()
                        .any(|head| command.reconciliation_current(head)),
                    dispatched: command.work.dispatch.is_some(),
                    id: command.receipt.envelope.command_id,
                })
                .collect(),
            next: page.next,
        };
        Ok(CommandDiscovery {
            page: if interrupts_only {
                page
            } else {
                self.include_funding_work(request, page).await
            },
            heads_failed,
        })
    }
}
