use super::*;
use discovery_rules::{
    deferable, discovery_limit, idle_head_holds, needs_head, open_followup, open_stop, reads_heads,
    running_turn_holds, waits_for_turn,
};
use record::turn_head;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub struct InterruptPickup {
    pub command: AdmittedAgentCommand,
    pub lane: CommandLane,
}

#[derive(Clone, Debug)]
pub struct ScheduledAgentCommand {
    pub id: layer2_core::ids::AgentCommandId,
    pub interrupt: bool,
    /// Fully validated queue row from the dedicated interrupt scan.
    pub pending_interrupt: Option<Box<InterruptPickup>>,
    pub turn_wait_agent: Option<layer2_core::AgentId>,
    pub dispatched: bool,
    pub reconcile_current: bool,
    pub streaming_progress: bool,
}

pub struct CommandDiscovery {
    pub page: Page<ScheduledAgentCommand>,
    pub heads_failed: bool,
}

// formal: core — Say whether the record is an open Stop. | In-memory record | Read its kind and dispatch. | agent_command_worker::discovery_rules::open_stop
fn pending_interrupt(command: &AdmittedAgentCommand) -> bool {
    open_stop(waiting(command))
}

// formal: core — Say whether another owner may keep the work of this record. | In-memory record | Read its values and its target turn. | agent_command_worker::discovery_rules::deferable
fn leaves_to_owner(command: &AdmittedAgentCommand, now: Option<u64>) -> bool {
    deferable(waiting(command), command.target_turn, now)
}

impl AgentCommandWorker {
    /// Head reads are optional scheduling hints. Unavailable hints must not
    /// prevent the authoritative reconciliation from making progress.
    // formal: no decision — Discover one page of all open commands.
    pub async fn discover_scheduled(
        &self,
        request: &PageRequest,
    ) -> Result<CommandDiscovery, CommandLedgerError> {
        self.discover_scheduled_page(request, false).await
    }

    // formal: core — Offer one page of open commands and leave out those that another worker or a running turn holds. | AgentCommandWorkerStore and OwnershipCoordinator | Read the heads and the owners beside each other and read the clock again after them. A failed read of the heads hides nothing. The cursor of the scan is kept for a page with few rows. Also decided by agent_command_worker::discovery_rules::discovery_limit, agent_command_worker::discovery_rules::open_stop, agent_command_worker::discovery_rules::open_followup, agent_command_worker::discovery_rules::deferable, agent_command_worker::discovery_rules::waits_for_turn, agent_command_worker::discovery_rules::needs_head, agent_command_worker::discovery_rules::reads_heads, agent_command_worker::discovery_rules::idle_head_holds. | agent_command_worker::discovery_rules::running_turn_holds
    pub async fn discover_scheduled_page(
        &self,
        request: &PageRequest,
        interrupts_only: bool,
    ) -> Result<CommandDiscovery, CommandLedgerError> {
        if !discovery_limit(request.limit, MAX_COMMAND_RECONCILE_HEADS) {
            return Err(CommandLedgerError::Invalid);
        }
        let started = tokio::time::Instant::now();
        let (mut page, observed) = self.discover_with_owners(request).await?;
        if interrupts_only {
            // Keep the scanned ledger cursor, including on sparse pages.
            page.items.retain(pending_interrupt);
        }
        let now = current_seconds();
        let recheck = self.dispatched_recheck_delay.as_nanos();
        let ids: Vec<_> = page
            .items
            .iter()
            .filter(|command| needs_head(waiting(command), recheck, now))
            .map(|command| command.receipt.envelope.agent_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut heads_failed = false;
        let heads = async {
            if !reads_heads(ids.len(), recheck, self.ownership.is_some()) {
                return Vec::new();
            }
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
        // These independent hints share the same page. Recheck foreign leases
        // after all reads so a slow head lookup cannot hide an owner handoff.
        let mut candidates = BTreeMap::<_, Vec<_>>::new();
        let owners = async {
            let Some(ownership) = &self.ownership else {
                return Default::default();
            };
            let now = current_seconds();
            for command in page
                .items
                .iter()
                .filter(|command| leaves_to_owner(command, now))
            {
                candidates
                    .entry(&command.receipt.envelope.agent_id)
                    .or_default()
                    .push(command);
            }
            if candidates.is_empty() {
                return Default::default();
            }
            ownership
                .observe_page_owners(
                    candidates.keys().copied(),
                    observed.map(|rows| (started, rows)),
                )
                .await
        };
        let (heads, mut owners) = tokio::join!(heads, owners);
        let mut scheduled = Page {
            items: page
                .items
                .iter()
                .map(|command| ScheduledAgentCommand {
                    interrupt: pending_interrupt(command),
                    pending_interrupt: None,
                    turn_wait_agent: waits_for_turn(
                        waiting(command),
                        command.receipt.envelope.is_first_message(),
                    )
                    .then(|| command.receipt.envelope.agent_id.clone()),
                    reconcile_current: heads
                        .iter()
                        .any(|head| command.reconciliation_current(head)),
                    streaming_progress: heads.iter().any(|head| command.streaming_progress(head)),
                    dispatched: command.work.dispatch.is_some(),
                    id: command.receipt.envelope.command_id.clone(),
                })
                .collect(),
            next: page.next,
        };
        if !interrupts_only {
            scheduled = self.include_funding_work(request, scheduled).await;
        }
        // A follow-up and its active turn can be on different ledger pages.
        // Several prompts may queue before the first turn starts. The head
        // must cover both the admission cursor and the current turn.
        let checked = current_seconds();
        let mut deferred: BTreeSet<_> = page
            .items
            .iter()
            .filter(|command| open_followup(waiting(command), checked))
            .filter(|command| {
                let agent = command.receipt.envelope.agent_id.as_str();
                heads.iter().any(|head| {
                    running_turn_holds(turn_head(head), agent, command.receipt.event_cursor)
                })
            })
            .map(|command| &command.receipt.envelope.command_id)
            .collect();
        if let Some(ownership) = &self.ownership {
            for head in &heads {
                let unowned = owners.unowned.contains(&head.agent_id);
                // An Agent with an owner needs no question for another member.
                let parent = head.sandbox_id.as_ref().filter(|_| unowned);
                let other_member =
                    parent.map(|parent| ownership.defer_unowned_prompt(&head.agent_id, parent));
                if !idle_head_holds(turn_head(head), unowned, other_member) {
                    continue;
                }
                deferred.extend(
                    candidates
                        .get(&head.agent_id)
                        .into_iter()
                        .flatten()
                        .filter(|command| open_followup(waiting(command), checked))
                        .map(|command| &command.receipt.envelope.command_id),
                );
            }
            deferred.extend(
                candidates
                    .into_iter()
                    .filter(|(id, _)| {
                        ownership.defer_reconciliation_for_foreign_owner(&mut owners, id)
                    })
                    .flat_map(|(_, group)| group)
                    .filter(|command| leaves_to_owner(command, checked))
                    .map(|command| &command.receipt.envelope.command_id),
            );
        }
        scheduled.items.retain(|item| !deferred.contains(&item.id));
        Ok(CommandDiscovery {
            page: scheduled,
            heads_failed,
        })
    }
}
