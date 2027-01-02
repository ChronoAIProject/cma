use crate::sandbox::agent_io::ExternalEventContinuationPolicy as _;
use async_trait::async_trait;
use cma_operation_runner::fenced_timeout::turn_claim_rules::{
    turn_queue_entry, TurnQueueAgent, TurnQueueFacts,
};
use cma_operation_runner::fenced_timeout::turn_dispatch_rules::{
    turn_latest_started, turn_personal_policy, PersonalPolicy,
};
use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_lease_matches, turn_memory_bind, turn_memory_scan, turn_memory_work, turn_reconcile_head, turn_renewal, turn_selection,
    MemoryBind, MemoryBindStep, MemoryScan, MemoryWork, MemoryWorkStep, Renewal, SelectedCommand,
};

use crate::sandbox::agent_io::{
    is_bound_trigger_first, AdmittedAgentCommand, AgentActor, AgentCommand,
    AgentCommandWorkerStore, AgentInputOrder, AgentResponseStatus, AgentSourceKind, CommandClaim,
    CommandClaimRequest, CommandFailureCode, CommandLedgerError,
};
use crate::sandbox::store::InMemorySandboxStore;
use crate::sandbox::{AgentStatus, QueuedMessageState};

#[cfg(test)]
#[path = "agent_command_order_tests.rs"]
mod order_tests;

#[cfg(test)]
thread_local! {
    static BIND_ENTRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

// formal: open — Apply the selected policy, continuation and audit gates under the memory transaction. The policy snapshot, retained parent, command bind and audit still check their exact records. | cma_operation_runner::fenced_timeout::turn_rules::turn_memory_bind
pub(super) fn bind_dispatch(
    state: &mut super::State,
    mutation: &crate::sandbox::store::AgentConversationMutation,
) -> Result<(), crate::sandbox::store::SandboxStoreError> {
    use crate::sandbox::store::SandboxStoreError;
    let start = MemoryBind::Start {
        claim: mutation.command_claim.is_some(),
    };
    if turn_memory_bind(start) == MemoryBindStep::Done {
        return Ok(());
    }
    let claim = mutation
        .command_claim
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    let lane = state.agent_command_orders.get(&claim.agent_id);
    let current = state.agents.get(&claim.agent_id);
    let custody = MemoryBind::Custody {
        lane: lane.is_some(),
        agent: current.is_some(),
    };
    if turn_memory_bind(custody) != MemoryBindStep::ReadPolicy {
        return Err(SandboxStoreError::Conflict);
    }
    let lane = lane.ok_or(SandboxStoreError::Conflict)?;
    let current = current.ok_or(SandboxStoreError::Conflict)?;
    let fence = mutation.execution_fence.as_ref();
    let preflight = MemoryBind::Policy {
        execution: fence.is_some(),
        policy: false,
    };
    let policy = if turn_memory_bind(preflight) == MemoryBindStep::ReadCommand {
        state.resource_policies.get(&current.sandbox_id)
    } else {
        None
    };
    let authority = MemoryBind::Policy {
        execution: fence.is_some(),
        policy: policy.is_some(),
    };
    match turn_memory_bind(authority) {
        MemoryBindStep::ValidateExecution => {
            let fence = fence.ok_or(SandboxStoreError::Conflict)?;
            super::bindings::require_conversation_authority(state, fence.binding_authority())?;
            let snapshot = super::resource_access::snapshot(state, &fence.target())
                .map_err(|_| SandboxStoreError::Conflict)?;
            fence
                .validate_snapshot(&snapshot)
                .map_err(|_| SandboxStoreError::Conflict)?;
        }
        MemoryBindStep::ReadPersonal => {
            let policy = policy.ok_or(SandboxStoreError::Conflict)?;
            let sandbox = state.sandboxes.get(&current.sandbox_id);
            let owner = sandbox.map(|sandbox| policy.personal_owner_of(sandbox));
            match turn_personal_policy(owner) {
                PersonalPolicy::ReadCommand => {}
                PersonalPolicy::Corrupt(error) => {
                    return Err(SandboxStoreError::Corrupt(error.to_string()));
                }
                PersonalPolicy::Conflict => return Err(SandboxStoreError::Conflict),
            }
        }
        MemoryBindStep::ReadCommand => {}
        _ => return Err(SandboxStoreError::Conflict),
    }
    let starts: Vec<_> = state
        .agent_logs
        .get(&claim.agent_id)
        .into_iter()
        .flatten()
        .map(|entry| match entry.kind {
            crate::sandbox::AgentLogKind::TurnStarted { turn_sequence, .. } => Some(turn_sequence),
            _ => None,
        })
        .collect();
    let latest_turn = turn_latest_started(&starts);
    let envelope = &state
        .agent_commands
        .get(&claim.command_id)
        .ok_or(SandboxStoreError::Conflict)?
        .receipt
        .envelope;
    let proof = envelope.continuation.as_ref();
    let parent = proof.and_then(|proof| state.agent_commands.get(&proof.parent_command_id));
    let continuation = MemoryBind::Parent {
        continuation: proof.is_some(),
        retained: parent.is_some(),
    };
    match turn_memory_bind(continuation) {
        MemoryBindStep::ValidateParent => {
            let proof = proof.ok_or(SandboxStoreError::Conflict)?;
            let parent = parent.ok_or(SandboxStoreError::Conflict)?;
            proof
                .require_parent(envelope, &parent.receipt)
                .map_err(|_| SandboxStoreError::Conflict)?;
        }
        MemoryBindStep::Bind => {}
        _ => return Err(SandboxStoreError::Conflict),
    }
    let command = state
        .agent_commands
        .get_mut(&claim.command_id)
        .ok_or(SandboxStoreError::Conflict)?;
    #[cfg(test)]
    BIND_ENTRIES.with(|entries| entries.set(entries.get() + 1));
    let dispatch = crate::sandbox::agent_io::bind_command_dispatch(
        command,
        lane,
        current,
        latest_turn,
        mutation,
        &crate::now_rfc3339(),
    )
    .map_err(|error| match error {
        CommandLedgerError::Corrupt => SandboxStoreError::Corrupt(error.to_string()),
        _ => SandboxStoreError::Conflict,
    })?;
    if turn_memory_bind(MemoryBind::Bound {
        execution: fence.is_some(),
    }) == MemoryBindStep::Audit
    {
        let fence = fence.ok_or(SandboxStoreError::Conflict)?;
        let evidence = fence
            .authorization_audit()
            .map_err(|_| SandboxStoreError::Conflict)?;
        let audit = crate::sandbox::agent_io::CommandAuthorizationAudit::new(
            command,
            crate::sandbox::agent_io::CommandAuthorizationEffect::Dispatch { dispatch },
            vec![evidence],
        )
        .map_err(|_| SandboxStoreError::Conflict)?;
        super::command_audit::append(state, audit).map_err(|_| SandboxStoreError::Conflict)?;
    }
    Ok(())
}

pub(super) fn reconcile(
    state: &mut super::State,
    id: &crate::ids::AgentCommandId,
) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    use crate::sandbox::agent_io::CommandEvidence;
    let mut command = state
        .agent_commands
        .get(id)
        .cloned()
        .ok_or(CommandLedgerError::NotFound)?;
    command.validate()?;
    let observed = MemoryWork::Readback {
        dispatched: command.work.dispatch.is_some(),
        terminal: command.status.is_terminal(),
    };
    if turn_memory_work(observed) == MemoryWorkStep::Return {
        return Ok(command);
    }
    let agent_id = command.receipt.envelope.agent_id.clone();
    let agent = state
        .agents
        .get(&agent_id)
        .ok_or(CommandLedgerError::NotFound)?;
    let mut lane = state
        .agent_command_orders
        .get(&agent_id)
        .cloned()
        .ok_or(CommandLedgerError::Corrupt)?;
    let mut evidence = CommandEvidence::new(&command)?;
    for entry in state.agent_logs.get(&agent_id).into_iter().flatten() {
        evidence.observe(entry)?;
    }
    let retry = MemoryWork::RetryAuthority {
        deferred: evidence.has_source_deferred(),
    };
    let retry_current = turn_memory_work(retry) == MemoryWorkStep::VerifyRetry
        && super::bindings::continuation_retry_authority(state, &command.receipt.envelope);
    let changed = evidence.apply_with_continuation_retry(&mut command, &mut lane, agent, retry_current)?;
    if turn_memory_work(MemoryWork::Evidence { changed }) == MemoryWorkStep::Publish {
        state.agent_commands.insert(id.clone(), command.clone());
        state.agent_command_orders.insert(agent_id, lane);
    }
    Ok(command)
}

#[async_trait]
impl AgentCommandWorkerStore for InMemorySandboxStore {
    async fn command_reconcile_heads(
        &self,
        agent_ids: &[crate::AgentId],
    ) -> Result<Vec<crate::sandbox::agent_io::CommandReconcileHead>, CommandLedgerError> {
        use crate::sandbox::agent_io::{CommandReconcileHead, MAX_COMMAND_RECONCILE_HEADS};
        if agent_ids.len() > MAX_COMMAND_RECONCILE_HEADS {
            return Err(CommandLedgerError::Invalid);
        }
        let state = self.lock();
        Ok(agent_ids
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .filter_map(|id| state.agents.get(id))
            .map(|agent| CommandReconcileHead {
                agent_id: agent.id.clone(),
                sandbox_id: Some(agent.sandbox_id.clone()),
                last_seq: agent.conversation.last_seq,
                status: agent.status,
                // formal: blocked — Qualify the working head using the retained external wait. | TurnTimeout approval lookup | turn_reconcile_head consumes the actual status and optional wait. | sandbox::agent_operation_tests::turn_timeout_tests::command_status_uses_the_same_external_wait_without_native_approval_actions
                working_without_approval: turn_reconcile_head(
                    agent.status == AgentStatus::Working,
                    agent.conversation.turn_timeout.as_ref()
                        .map(|policy| policy.is_waiting_for_external_approval()),
                ),
                runtime_generation: agent.conversation.runtime_generation,
                active_turn: agent.conversation.active_turn,
            })
            .collect())
    }

    async fn reject_unclaimed_command(
        &self,
        id: &crate::ids::AgentCommandId,
        expected_revision: u64,
        code: CommandFailureCode,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        let mut state = self.lock();
        let mut command = state
            .agent_commands
            .get(id)
            .cloned()
            .ok_or(CommandLedgerError::NotFound)?;
        let pending = MemoryWork::Refuse {
            startup: super::startup_commands::pending_startup(&state, &command),
        };
        if turn_memory_work(pending) == MemoryWorkStep::Stale {
            return Err(CommandLedgerError::StaleClaim);
        }
        command.reject_unclaimed(expected_revision, code, now)?;
        command.validate()?;
        state.agent_commands.insert(id.clone(), command);
        Ok(())
    }

    async fn command_work_page(
        &self,
        page: &crate::sandbox::store::PageRequest,
    ) -> Result<crate::sandbox::store::Page<AdmittedAgentCommand>, CommandLedgerError> {
        crate::sandbox::store::PageRequest::new(page.limit, page.cursor.clone())
            .map_err(|_| CommandLedgerError::Invalid)?;
        let state = self.lock();
        let mut items: Vec<_> = state
            .agent_commands
            .values()
            .filter(|record| {
                !record.status.is_terminal()
                    && !super::startup_commands::pending_startup(&state, record)
                    && page
                        .cursor
                        .as_deref()
                        .is_none_or(|cursor| record.receipt.envelope.command_id.as_str() > cursor)
            })
            .collect();
        items.sort_by(|a, b| {
            a.receipt
                .envelope
                .command_id
                .cmp(&b.receipt.envelope.command_id)
        });
        crate::sandbox::agent_io::finish_command_work_page(
            items
                .into_iter()
                .take(usize::from(page.limit) + 1)
                .cloned()
                .collect(),
            page,
        )
    }

    async fn reconcile_command(
        &self,
        id: &crate::ids::AgentCommandId,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        reconcile(&mut self.lock(), id)
    }

    async fn claim_next_command(
        &self,
        request: CommandClaimRequest,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        claim_next(self, request, None)
    }

    async fn claim_observed_command(
        &self,
        request: CommandClaimRequest,
        command_id: &crate::ids::AgentCommandId,
        expected_revision: u64,
    ) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
        claim_next(self, request, Some((command_id, expected_revision)))
    }

    async fn renew_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
        expires_at: String,
    ) -> Result<(), CommandLedgerError> {
        let request = CommandClaimRequest {
            agent_id: claim.agent_id.clone(),
            holder: claim.holder.clone(),
            now: now.clone(),
            expires_at: expires_at.clone(),
        };
        request.validate()?;
        change(self, claim, &now, |command, lane| {
            let previous = command
                .work
                .lease
                .as_ref()
                .ok_or(CommandLedgerError::StaleClaim)?;
            let next = match turn_renewal(
                crate::seconds_from_rfc3339(&previous.expires_at),
                crate::seconds_from_rfc3339(&expires_at),
                command.revision,
            ) {
                Renewal::Invalid => return Err(CommandLedgerError::Invalid),
                Renewal::Corrupt => return Err(CommandLedgerError::Corrupt),
                Renewal::Extend(next) => next,
            };
            command.work.lease.as_mut().unwrap().expires_at = expires_at.clone();
            lane.lease.as_mut().unwrap().expires_at = expires_at;
            command.revision = next;
            Ok(())
        })
        .map(|_| ())
    }

    async fn release_command_claim(
        &self,
        claim: &CommandClaim,
        now: String,
    ) -> Result<(), CommandLedgerError> {
        change(self, claim, &now, |command, lane| {
            let release = MemoryWork::Release {
                revision: command.revision,
            };
            let MemoryWorkStep::Release(revision) = turn_memory_work(release) else {
                return Err(CommandLedgerError::Corrupt);
            };
            command.work.lease = None;
            lane.lease = None;
            command.revision = revision;
            Ok(())
        })
        .map(|_| ())
    }

    async fn reject_command(
        &self,
        claim: &CommandClaim,
        code: CommandFailureCode,
        now: String,
    ) -> Result<AdmittedAgentCommand, CommandLedgerError> {
        change(self, claim, &now, |command, lane| {
            command.reject_before_dispatch(claim, code, now.clone())?;
            lane.lease = None;
            Ok(())
        })
    }
}

fn change(
    store: &InMemorySandboxStore,
    claim: &CommandClaim,
    now: &str,
    update: impl FnOnce(
        &mut AdmittedAgentCommand,
        &mut crate::sandbox::agent_io::CommandLane,
    ) -> Result<(), CommandLedgerError>,
) -> Result<AdmittedAgentCommand, CommandLedgerError> {
    let mut state = store.lock();
    let mut lane = state
        .agent_command_orders
        .get(&claim.agent_id)
        .cloned()
        .ok_or(CommandLedgerError::StaleClaim)?;
    let mut command = state
        .agent_commands
        .get(&claim.command_id)
        .cloned()
        .ok_or(CommandLedgerError::StaleClaim)?;
    lane.require_claim(claim, now)?;
    command.require_claim(claim, now)?;
    let mutation = MemoryWork::Mutation {
        same_lease: turn_lease_matches(
            lane.lease.as_ref().map(crate::sandbox::agent_io::CommandLease::turn_lease),
            command.work.lease.as_ref().map(crate::sandbox::agent_io::CommandLease::turn_lease),
        ),
    };
    if turn_memory_work(mutation) != MemoryWorkStep::Update {
        return Err(CommandLedgerError::Corrupt);
    }
    update(&mut command, &mut lane)?;
    command.validate()?;
    state
        .agent_command_orders
        .insert(claim.agent_id.clone(), lane);
    state
        .agent_commands
        .insert(claim.command_id.clone(), command.clone());
    Ok(command)
}

fn claim_next(
    store: &InMemorySandboxStore,
    request: CommandClaimRequest,
    observed: Option<(&crate::ids::AgentCommandId, u64)>,
) -> Result<Option<AdmittedAgentCommand>, CommandLedgerError> {
    request.validate()?;
    let mut state = store.lock();
    let lane = state.agent_command_orders.get(&request.agent_id).cloned();
    let availability = MemoryWork::Lane {
        live: lane.as_ref().map(|lane| {
            lane.lease.as_ref().is_some_and(|lease| lease.live_at(&request.now))
        }),
    };
    if turn_memory_work(availability) == MemoryWorkStep::Skip {
        return Ok(None);
    }
    let Some(mut lane) = lane else {
        return Ok(None);
    };
    let agent = state.agents.get(&request.agent_id);
    let mut waiting: Vec<_> = state
        .agent_commands
        .values()
        .filter(|command| command.receipt.envelope.agent_id == request.agent_id)
        .collect();
    waiting.sort_by_key(|command| command.queue_priority());
    let mut held = false;
    let mut selected = None;
    for command in waiting {
        command.validate()?;
        let startup = super::startup_commands::pending_startup(&state, command);
        let message = matches!(
            command.receipt.envelope.command,
            AgentCommand::Message { .. }
        );
        let holds = command.holds_message_order(&request.now);
        if turn_memory_scan(held, startup, holds, message, None) == MemoryScan::Hold {
            held = true;
            continue;
        }
        let envelope = &command.receipt.envelope;
        let facts = TurnQueueFacts {
            order: command.receipt.agent_order,
            replacement: matches!(
                envelope.command,
                AgentCommand::Message {
                    order: AgentInputOrder::InterruptAfterTurn { .. },
                    ..
                }
            ),
            message: matches!(envelope.command, AgentCommand::Message { .. }),
            onboarding: envelope.source.kind == AgentSourceKind::Onboarding,
            queued: command.status == AgentResponseStatus::Queued,
            waiting_channel: command.status == AgentResponseStatus::WaitingAction
                && matches!(envelope.actor, AgentActor::Channel { .. }),
            dispatched: command.work.dispatch.is_some(),
            live_lease: command
                .work
                .lease
                .as_ref()
                .is_some_and(|lease| lease.live_at(&request.now)),
            expired: command.queue_expired(&request.now),
            deferred: !command.continuation_retry_delay(&request.now).is_zero(),
            agent: agent.map(|agent| TurnQueueAgent {
                restart_order: agent.work.pre_restart_command_order,
                live: agent.status.is_live(),
                stopping: agent.requested_stop_reason.is_some(),
                operation_blocks: agent
                    .conversation
                    .operation
                    .as_ref()
                    .is_some_and(|operation| operation.blocks_dispatch()),
                timeout_blocks: agent
                    .conversation
                    .turn_timeout
                    .as_ref()
                    .is_some_and(|timeout| timeout.blocks_dispatch()),
                ready: agent.status == AgentStatus::Ready,
                work_settled: agent.work.is_settled(),
                active_turn: agent.conversation.active_turn.is_some(),
                prior_messages_delivered: agent
                    .conversation
                    .queued_messages
                    .iter()
                    .all(|message| message.state == QueuedMessageState::Delivered),
                first_message_allows: agent.conversation.first_message.as_ref().is_none_or(
                    |first| first.is_terminal() || is_bound_trigger_first(command, agent),
                ),
            }),
        };
        let (_, row) = turn_queue_entry(facts);
        match turn_memory_scan(held, startup, holds, message, Some(row.ready)) {
            MemoryScan::Select => {
                selected = Some(command.clone());
                break;
            }
            MemoryScan::Skip => {}
            MemoryScan::SkipWithHold => held = true,
            MemoryScan::Hold | MemoryScan::Readiness => return Err(CommandLedgerError::Corrupt),
        }
    }
    let Some(mut command) = selected else {
        return Ok(None);
    };
    let selected = SelectedCommand {
        id: command.receipt.envelope.command_id.as_str(),
        revision: command.revision,
    };
    let observed = observed.map(|(id, revision)| SelectedCommand {
        id: id.as_str(),
        revision,
    });
    if !turn_selection(observed, selected) {
        return Ok(None);
    }
    if !lane.claim(&mut command, &request)? {
        return Ok(None);
    }
    state.agent_command_orders.insert(request.agent_id, lane);
    state
        .agent_commands
        .insert(command.receipt.envelope.command_id.clone(), command.clone());
    Ok(Some(command))
}
