use super::*;
use cma_core_store::agent_command_worker_store::{
    rules::row_is_next,
    scan_rules::{inside_frontier, listed_page, scan_frontier, Frontier},
};
use run_rules::funding_due;
use std::collections::BTreeMap;

impl AgentCommandWorker {
    // formal: core — Settle the model funding of a command that ended or was dispatched. | AgentTurnFunding | A late or failed settlement is logged and looked at again after the pause. Also decided by agent_command_worker::run_rules::funding_pause. | agent_command_worker::run_rules::funding_due
    pub(super) async fn reconcile_funding(&self, command: &AdmittedAgentCommand) -> Duration {
        let Some(funding) = &self.model_funding else {
            return Duration::ZERO;
        };
        if !funding_due(waiting(command)) {
            return Duration::ZERO;
        }
        let result = tokio::time::timeout(IO_BOUND, funding.reconcile_message(command)).await;
        let open = !matches!(result, Ok(Ok(())));
        if open {
            tracing::warn!(command_id = %command.receipt.envelope.command_id,
                error_kind = ?result, "Model funding settlement is unresolved");
        }
        pause(funding_pause(open, UNCLAIMED_RECHECK_DELAY.as_nanos()))
    }

    /// Merge two equally bounded, ordered indexes using the shared command-ID
    /// cursor. Funding obligations remain discoverable after ledger termination.
    // formal: core — Add the commands with open model funding to one page. | AgentTurnFunding and ordered map | A late, failed or wrong list leaves the page as it was. Both lists count up to the place that both have reached. A row that is left over moves the cursor back to the last row of the page. Also decided by cma_core_store::agent_command_worker_store::scan_rules::listed_page, cma_core_store::agent_command_worker_store::scan_rules::inside_frontier, cma_core_store::agent_command_worker_store::rules::row_is_next. | cma_core_store::agent_command_worker_store::scan_rules::scan_frontier
    pub(super) async fn include_funding_work(
        &self,
        request: &PageRequest,
        ordinary: Page<ScheduledAgentCommand>,
    ) -> Page<ScheduledAgentCommand> {
        let Some(funding) = &self.model_funding else {
            return ordinary;
        };
        let result =
            tokio::time::timeout(Duration::from_secs(1), funding.pending_commands(request)).await;
        let Ok(Ok(pending)) = result else {
            tracing::warn!(error_kind = ?result, "Pending model funding discovery unavailable");
            return ordinary;
        };
        let limit = usize::from(request.limit);
        let mut previous = request.cursor.as_deref();
        let listed = listed_page(
            request.limit,
            pending.items.len(),
            pending.items.last().map(|last| last.as_str()),
            pending.next.as_deref(),
        );
        if !listed
            || !pending.items.iter().all(|id| {
                let ordered = row_is_next(false, previous, id.as_str());
                previous = Some(id.as_str());
                ordered
            })
        {
            tracing::warn!("Pending model funding discovery returned an invalid page");
            return ordinary;
        }
        // Advance only as far as both sources were examined. A sparse ledger
        // page may have an advancing cursor without any decoded commands.
        let behind = scan_frontier(ordinary.next.as_deref(), pending.next.as_deref());
        let frontier = match behind {
            Frontier::Open => None,
            Frontier::First => ordinary.next,
            Frontier::Second => pending.next,
        };
        let mut items: BTreeMap<_, _> = ordinary
            .items
            .into_iter()
            .map(|item| (item.id.to_string(), item))
            .collect();
        for id in pending.items {
            let item = items
                .entry(id.to_string())
                .or_insert_with(|| ScheduledAgentCommand {
                    id,
                    interrupt: false,
                    pending_interrupt: None,
                    turn_wait_agent: None,
                    dispatched: false,
                    reconcile_current: false,
                    streaming_progress: false,
                });
            item.reconcile_current = false;
            item.streaming_progress = false;
        }
        let mut examined = items
            .into_iter()
            .take_while(|(id, _)| inside_frontier(id, frontier.as_deref()))
            .map(|(_, item)| item);
        let items: Vec<_> = examined.by_ref().take(limit).collect();
        let next = if examined.next().is_some() {
            items.last().map(|item| item.id.to_string())
        } else {
            frontier
        };
        Page { items, next }
    }
}
