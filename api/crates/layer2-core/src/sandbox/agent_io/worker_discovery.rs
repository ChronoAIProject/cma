use super::*;
use crate::sandbox::store::{Page, PageRequest};
use cma_operation_runner::agent_ownership::coordinator_rules::{defer_idle_prompt, waits_for_agent_turn};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct InterruptPickup {
    pub command: AdmittedAgentCommand,
    pub lane: CommandLane,
}

#[derive(Clone, Debug)]
pub struct ScheduledAgentCommand {
    pub id: crate::ids::AgentCommandId,
    pub interrupt: bool,
    /// Fully validated queue row from the dedicated interrupt scan.
    pub pending_interrupt: Option<Box<InterruptPickup>>,
    pub turn_wait_agent: Option<crate::AgentId>,
    pub dispatched: bool,
    pub reconcile_current: bool,
    pub streaming_progress: bool,
}

pub struct CommandDiscovery {
    pub page: Page<ScheduledAgentCommand>,
    pub heads_failed: bool,
}

fn pending_interrupt(command: &AdmittedAgentCommand) -> bool {
    command.work.dispatch.is_none() && command.receipt.envelope.command == AgentCommand::Interrupt
}

fn pending_followup(command: &AdmittedAgentCommand, at: &str) -> bool {
    command.receipt.envelope.is_interactive_followup()
        && command.awaiting_claim(at)
        && !command.queue_expired(at)
}

fn deferable(command: &AdmittedAgentCommand, at: &str) -> bool {
    command.work.dispatch.is_some()
        || pending_followup(command, at)
        || (pending_interrupt(command)
            && command.target_turn.is_some()
            && command.awaiting_claim(at))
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
        let started = tokio::time::Instant::now();
        let (mut page, observed) = self.discover_with_owners(request).await?;
        if interrupts_only {
            // Keep the scanned ledger cursor, including on sparse pages.
            page.items.retain(pending_interrupt);
        }
        let now = crate::now_rfc3339();
        let ids: Vec<_> = page
            .items
            .iter()
            .filter(|command| {
                (!self.dispatched_recheck_delay.is_zero() && command.work.dispatch.is_some())
                    || pending_followup(command, &now)
            })
            .map(|command| command.receipt.envelope.agent_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut heads_failed = false;
        let heads = async {
            if ids.is_empty()
                || (self.dispatched_recheck_delay.is_zero() && self.ownership.is_none())
            {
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
            let now = crate::now_rfc3339();
            for command in page.items.iter().filter(|command| deferable(command, &now)) {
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
                    turn_wait_agent: waits_for_agent_turn(
                        command.work.dispatch.is_some(),
                        command.receipt.envelope.is_interactive_followup(),
                        command.receipt.envelope.is_first_message(),
                        command.receipt.envelope.command == AgentCommand::Interrupt,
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
        let checked = crate::now_rfc3339();
        let mut deferred: BTreeSet<_> = page
            .items
            .iter()
            .filter(|command| pending_followup(command, &checked))
            .filter(|command| {
                heads.iter().any(|head| {
                    head.agent_id == command.receipt.envelope.agent_id
                        && head.status == crate::sandbox::AgentStatus::Working
                        && head
                            .runtime_generation
                            .is_some_and(|generation| generation > 0)
                        && head.last_seq >= command.receipt.event_cursor
                        && head
                            .active_turn
                            .is_some_and(|turn| turn > 0 && turn <= head.last_seq)
                })
            })
            .map(|command| &command.receipt.envelope.command_id)
            .collect();
        if let Some(ownership) = &self.ownership {
            for head in &heads {
                let live = head.status.is_live();
                let unowned = owners.unowned().contains(&head.agent_id);
                let preferred = head
                    .sandbox_id
                    .as_ref()
                    .filter(|_| live && head.active_turn.is_none() && unowned)
                    .map(|parent| ownership.defer_unowned_prompt(&head.agent_id, parent));
                if !defer_idle_prompt(live, head.active_turn, unowned, preferred) {
                    continue;
                }
                deferred.extend(
                    candidates
                        .get(&head.agent_id)
                        .into_iter()
                        .flatten()
                        .filter(|command| pending_followup(command, &checked))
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
                    .filter(|command| deferable(command, &checked))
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
