use super::super::pause_fences::MemoryLifecycleWriteMode;
use super::*;
use crate::sandbox::store::{
    validate_checkpoint_mutation, validate_lifecycle_mutation, SandboxCheckpointMutation,
    SandboxLifecycleAgentMutation, SandboxLifecycleExecutionStore, SandboxLifecycleMutation,
};
use crate::sandbox::AgentStatus;
use cma_operation_runner::{
    fenced_timeout::{
        pause_cancellation_authorized,
        pause_rules::{pause_restore_plan, ParkedAgent, ParkedAgentRecord, PauseRestoreStep},
        pause_store_rules::{
            pause_journal_route, pause_lifecycle_route, pause_lifecycle_write, pause_observed_pair,
            PauseJournalRoute, PauseLifecycleRevision,
        },
        revive_rules::{forward_publication, ForwardPublication},
        Confirmed, OperationContext, QuiescenceProof, RollbackCause,
    },
    receiver::receiver_operation_expiry,
};

#[async_trait]
impl SandboxLifecycleExecutionStore for InMemorySandboxStore {
    async fn sandbox_agents(
        &self,
        sandbox_id: &SandboxId,
        request: &PageRequest,
    ) -> Result<Page<Agent>, SandboxStoreError> {
        let values = self
            .lock()
            .agents
            .values()
            .filter(|agent| &agent.sandbox_id == sandbox_id)
            .map(|agent| (agent.id.to_string(), agent.clone()))
            .collect();
        page(values, request)
    }

    async fn publish_sandbox_checkpoint(
        &self,
        mutation: SandboxCheckpointMutation,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let current = state
            .sandboxes
            .get(&mutation.guard.sandbox_id)
            .ok_or(SandboxStoreError::NotFound)?;
        let agents = if mutation.nonblocking {
            Vec::new()
        } else {
            sandbox_agent_log_rows(&state, &current.id)
        };
        for (agent, _) in agents.iter().filter(|(agent, _)| agent.status.is_live()) {
            let logs = state
                .agent_logs
                .get(&agent.id)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if logs.len() as u64 != agent.conversation.last_seq
                || logs.iter().enumerate().any(|(offset, entry)| {
                    entry.agent_id != agent.id || entry.seq != offset as u64 + 1
                })
            {
                return Err(SandboxStoreError::SequenceConflict);
            }
        }
        validate_checkpoint_mutation(current, &agents, &mutation)?;

        let mut candidate = state.clone();
        let checkpoint_key = checkpoint_key(&mutation.sandbox);
        if candidate.checkpoints.contains_key(&checkpoint_key) {
            return Err(SandboxStoreError::Duplicate);
        }
        candidate
            .checkpoints
            .insert(checkpoint_key, mutation.checkpoint.clone());
        let retained = &mutation.sandbox.lifecycle.checkpoints;
        candidate.checkpoints.retain(|(sandbox_id, _), checkpoint| {
            sandbox_id != &mutation.sandbox.id
                || retained.latest.as_ref() == Some(checkpoint)
                || retained.previous.as_ref() == Some(checkpoint)
        });
        save_record!(
            candidate,
            sandboxes,
            mutation.sandbox.id.clone(),
            mutation.guard.expected_revision,
            mutation.sandbox
        )?;
        *state = candidate;
        Ok(())
    }

    async fn commit_sandbox_lifecycle(
        &self,
        mutation: SandboxLifecycleMutation,
    ) -> Result<(), SandboxStoreError> {
        self.commit_lifecycle(mutation, None, MemoryLifecycleWriteMode::Ordinary)
    }

    async fn reopen_refusal_snapshot(
        &self,
        id: &AgentId,
    ) -> Result<Option<crate::sandbox::store::AgentMessageSnapshot>, SandboxStoreError> {
        crate::sandbox::store::AgentConversationStore::agent_message_snapshot(self, id).await
    }

    async fn park_sandbox_reopen_refusal(
        &self,
        mutation: SandboxLifecycleMutation,
        fence: crate::sandbox::store::ReopenRefusalFence,
    ) -> Result<(), SandboxStoreError> {
        self.commit_lifecycle(mutation, Some(fence), MemoryLifecycleWriteMode::Ordinary)
    }
}

impl InMemorySandboxStore {
    /// Restore only the Agents parked by this Pause, after its current owner
    /// has closed Suspend dispatch and confirmed the original runtime ready.
    // formal: blocked — Apply the checked proof, stale-fence, replay, original authority, cohort and child restore plans before the live-custody swap. | Locked store and wall clock | The existing locked candidate is swapped only after the final live-custody check. | sandbox::store::memory::lifecycle_execution_tests::pause_rollback_publication_restores_only_the_current_parked_cohort_once
    pub fn publish_retained_pause_cancellation(
        &self,
        ctx: &OperationContext,
        proof: &QuiescenceProof,
        cause: RollbackCause,
        at: &str,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        use super::super::pause_marker::pause_cancellation_current;
        use cma_operation_runner::fenced_timeout::pause_store_rules::{
            pause_cancel_replay, pause_cancel_stage_source, pause_cancel_transition,
            pause_rollback_row, pause_stage_ready, PauseParkingObservation, PauseRollbackRow,
        };

        if !pause_cancellation_authorized(
            ctx,
            cause,
            ctx.quiescence_key().as_str(),
            proof.observation(),
        ) {
            return Ok(Confirmed::Superseded);
        }
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get(&ctx.sandbox_id) else {
            return Ok(Confirmed::Superseded);
        };
        match pause_rollback_row(current.status, current.operation_lease(), &ctx.lease) {
            PauseRollbackRow::StaleFence => return Ok(Confirmed::StaleFence),
            PauseRollbackRow::Superseded => return Ok(Confirmed::Superseded),
            PauseRollbackRow::Replay => {
                return Ok(pause_cancel_replay(
                    state
                        .pause_rollback_results
                        .get(&current.id)
                        .map(|(committed, reason)| (committed.receiver_claim(), *reason)),
                    ctx.receiver_claim(),
                    cause,
                ))
            }
            PauseRollbackRow::Stage(_) => {}
        }
        let Some(authority) = state.pause_authority.get(&current.id) else {
            return Ok(Confirmed::Superseded);
        };
        let Some(lease) = authority.observed_lease(current) else {
            return Ok(Confirmed::Superseded);
        };
        let mut observed = authority.context.clone();
        observed.lease = lease.clone();
        if !pause_cancellation_current(
            authority.cause,
            cause,
            observed.receiver_claim(),
            ctx.receiver_claim(),
        ) {
            return Ok(Confirmed::Superseded);
        }
        let parking = state
            .pause_parking
            .get(&current.id)
            .map(|parking| PauseParkingObservation {
                cohort: parking,
                id: parking.operation_id.as_str(),
                originating_fence: parking.originating_fence,
            });
        let (parking, home) =
            pause_cancel_stage_source(lease, parking, current.retained_home_recovery())
                .ok_or(SandboxStoreError::Conflict)?;
        let home_valid = home.validate_for(current).is_ok();
        if !pause_stage_ready(
            home_valid,
            home_valid
                .then(|| crate::seconds_from_rfc3339(at))
                .flatten(),
        ) {
            return Err(SandboxStoreError::Conflict);
        }

        let (revision, status) = pause_cancel_transition(current.revision)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut next = current.clone();
        next.lifecycle.home_recovery = None;
        next.lifecycle.paused_notice = None;
        next.status = status;
        next.failure = None;
        next.updated_at = at.to_owned();
        next.revision = revision;
        next.validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let mut candidate = state.clone();
        save_record!(
            candidate,
            sandboxes,
            current.id.clone(),
            current.revision,
            next
        )?;
        append_sandbox_event(
            &mut candidate,
            &current.id,
            at.to_owned(),
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Pausing,
                to: SandboxStatus::Active,
            },
        )?;
        let records = parking
            .agents
            .iter()
            .map(|(id, fence)| ParkedAgentRecord {
                id: id.as_str(),
                fence: *fence,
                observed: state.agents.get(id).map(|row| ParkedAgent {
                    id: row.id.as_str(),
                    parent: row.sandbox_id.as_str(),
                    owner: row.owner.as_str(),
                    fence: row.operation_fence(),
                    status: row.status,
                    generation: row.conversation.runtime_generation,
                    has_turn: row.conversation.active_turn.is_some(),
                    has_timeout: row.conversation.turn_timeout.is_some(),
                    row,
                }),
            })
            .collect::<Vec<_>>();
        let steps = pause_restore_plan(
            current.id.as_str(),
            current.owner.as_str(),
            ctx.runtime_generation,
            &records,
        );
        for step in steps {
            let parked = match step {
                PauseRestoreStep::Skip => continue,
                PauseRestoreStep::Refuse => return Err(SandboxStoreError::Conflict),
                PauseRestoreStep::Restore(row) => row,
            };
            let restored = restore_parked_agent(&state, parked, at)?;
            write_pause_lifecycle_agent(&mut candidate, restored, at)?;
            append_sandbox_event(
                &mut candidate,
                &current.id,
                at.to_owned(),
                SandboxEventKind::AgentStatusChanged {
                    agent_id: parked.id.clone(),
                    from: AgentStatus::Paused,
                    to: AgentStatus::Ready,
                },
            )?;
        }
        candidate
            .pause_rollback_results
            .insert(current.id.clone(), (observed, cause));
        candidate.pause_parking.remove(&current.id);
        candidate.pause_authority.remove(&current.id);
        if !lifecycle_lease_is_current(lease.observe())? {
            return Ok(Confirmed::Superseded);
        }
        *state = candidate;
        Ok(Confirmed::Applied(()))
    }

    /// Stage a numbered Pause cohort or publish a numbered Pause or Revive under live custody.
    // formal: core — Use the numbered path for the exact mutation under the current lease. | sandbox::store::pause_fences::pause_cohort_starts
    pub fn commit_numbered_sandbox_lifecycle(
        &self,
        mutation: SandboxLifecycleMutation,
    ) -> Result<(), SandboxStoreError> {
        self.commit_lifecycle(mutation, None, MemoryLifecycleWriteMode::Numbered)
    }

    // formal: blocked — The original admission/cohort and ordinary mutation paths remain; postclaim Pause uses the proved pause_lifecycle_route and checked Agent write plan, then the original guarded current-custody publication. | Store lock and aggregate validation | The shared old paths keep their original writer; only a selected Pause publication uses the checked Pause writer. | sandbox::store::memory::lifecycle_execution_tests::pause_publication_checks_the_store_clock_under_current_custody
    fn commit_lifecycle(
        &self,
        mutation: SandboxLifecycleMutation,
        refusal: Option<crate::sandbox::store::ReopenRefusalFence>,
        mode: MemoryLifecycleWriteMode,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let current = state
            .sandboxes
            .get(&mutation.guard.sandbox_id)
            .ok_or(SandboxStoreError::NotFound)?;
        if let Some(refusal) = refusal {
            let agent_matches = state.agents.get(&refusal.agent_id).is_some_and(|agent| {
                agent.sandbox_id == current.id && agent.revision == refusal.agent_revision
            });
            if refusal.owner.is_some()
                || !agent_matches
                || state.agent_message_checkpoints.get(&refusal.agent_id)
                    != refusal.checkpoint.as_deref()
            {
                return Err(SandboxStoreError::Conflict);
            }
        }
        let agents = sandbox_agent_log_rows(&state, &current.id);
        validate_lifecycle_mutation(current, &agents, &mutation)?;
        if current.lifecycle.checkpoint_capture.is_none()
            && mutation.sandbox.lifecycle.checkpoint_capture.is_some()
        {
            let rows = agents
                .iter()
                .map(|(agent, _)| agent.clone())
                .collect::<Vec<_>>();
            let workspaces = state
                .workspaces
                .values()
                .filter(|workspace| workspace.sandbox_id == current.id)
                .cloned()
                .collect::<Vec<_>>();
            super::super::checkpoint_capture::validate_checkpoint_capture_work(
                current,
                &rows,
                &workspaces,
            )?;
            let activities = super::maintenance::live_agent_activities(
                &state,
                &current.id,
                &mutation.appended_at,
            )?;
            super::super::checkpoint_capture::validate_checkpoint_capture_quiet(
                current,
                &activities,
                &mutation.appended_at,
            )?;
        }
        use super::super::pause_fences::{
            memory_lifecycle_publication, pause_cohort_agent, pause_cohort_starts, PauseCohortAgent,
        };

        let mut parking =
            pause_cohort_starts(mode, current.status, mutation.sandbox.status).then(Vec::new);
        let publication = memory_lifecycle_publication(
            mode,
            state.pause_parking.contains_key(&current.id),
            forward_publication(current.status, mutation.sandbox.status),
        );
        let publish_pause = pause_lifecycle_route(&publication);
        let mut candidate = state.clone();
        save_record!(
            candidate,
            sandboxes,
            mutation.sandbox.id.clone(),
            mutation.guard.expected_revision,
            mutation.sandbox
        )?;
        for mut change in mutation.agents {
            if let Some(agents) = &mut parking {
                let id = &change.agent.id;
                let previous = state.agents.get(id).ok_or(SandboxStoreError::NotFound)?;
                match pause_cohort_agent(
                    previous.status,
                    change.agent.status,
                    previous.operation_fence(),
                ) {
                    PauseCohortAgent::Unchanged => {}
                    PauseCohortAgent::FenceOverflow => return Err(SandboxStoreError::Conflict),
                    PauseCohortAgent::Parked(fence) => {
                        change.agent.hydrate_operation_fence(fence);
                        agents.push((previous.id.clone(), fence));
                    }
                }
            }
            if publish_pause {
                write_pause_lifecycle_agent(&mut candidate, change, &mutation.appended_at)?;
            } else {
                write_lifecycle_agent(&mut candidate, change, &mutation.appended_at)?;
            }
        }
        for event in mutation.events {
            append_sandbox_event(
                &mut candidate,
                &mutation.guard.sandbox_id,
                mutation.appended_at.clone(),
                event,
            )?;
        }
        let id = mutation.guard.sandbox_id;
        if let Some(mut agents) = parking {
            agents.sort_unstable_by(|left, right| left.0.cmp(&right.0));
            super::transactions::pause_parking::record_admission(&mut candidate, &id, agents)?;
        }
        if let Some(publication) = publication {
            if let ForwardPublication::Pause = publication {
                candidate.pause_parking.remove(&id);
                candidate.pause_authority.remove(&id);
            }
            let lease = current
                .in_flight_operation()
                .ok_or(SandboxStoreError::Conflict)?;
            // The event time can predate publication. Sample custody while
            // the mutex still protects the candidate swap.
            if !lifecycle_lease_is_current(lease.observe())? {
                return Err(SandboxStoreError::Conflict);
            }
        }
        *state = candidate;
        Ok(())
    }
}

// formal: blocked — Read the current lease against the physical clock while the candidate write remains locked. | std::time::SystemTime | Map a clock read failure to Conflict and use cma_operation_runner::receiver::receiver_operation_expiry for the actual phase and both stored time limits. | sandbox::store::memory::lifecycle_execution_tests::pause_publication_checks_the_store_clock_under_current_custody
fn lifecycle_lease_is_current(
    lease: cma_sandbox_domain::lease::LeaseObservation<'_>,
) -> Result<bool, SandboxStoreError> {
    let now_ms = super::transactions::store_clock_ms().map_err(|_| SandboxStoreError::Conflict)?;
    Ok(receiver_operation_expiry(lease.phase, lease.until_ms, lease.deadline_ms, now_ms).is_some())
}

// formal: blocked — Read the actual journal tail, apply the checked Paused restoration frame, and validate the resulting conversation. | Locked journal and aggregate validation | The locked log supplies its actual tail and the restored conversation is validated after the successor is selected. | sandbox::store::memory::lifecycle_execution_tests::pause_rollback_publication_restores_only_the_current_parked_cohort_once
fn restore_parked_agent(
    state: &State,
    parked: &Agent,
    at: &str,
) -> Result<SandboxLifecycleAgentMutation, SandboxStoreError> {
    use super::super::pause_logs::pause_log_tail;
    use cma_operation_runner::fenced_timeout::pause_store_rules::{
        pause_child_restore, PauseChildRestoreError,
    };

    let observed = super::maintenance::newest_agent_log(state, parked)?.map(|entry| entry.seq);
    let tail = pause_log_tail(observed, parked.conversation.last_seq)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    let plan = pause_child_restore(
        parked.conversation.conversation_id.is_some(),
        parked.conversation.runtime_generation.is_some(),
        parked.ready_at.is_some(),
        parked.revision,
        tail,
    )
    .map_err(|refusal| match refusal {
        PauseChildRestoreError::Conversation => {
            SandboxStoreError::Corrupt("invalid agent.conversation_id".into())
        }
        PauseChildRestoreError::Revision => {
            SandboxStoreError::Corrupt("invalid agent.revision".into())
        }
        PauseChildRestoreError::Sequence => SandboxStoreError::SequenceConflict,
    })?;
    let mut agent = parked.clone();
    agent.status = plan.to;
    agent.updated_at = at.to_owned();
    if plan.set_ready_at {
        agent.ready_at = Some(at.to_owned());
    }
    agent.revision = plan.revision;
    agent.conversation.last_seq = plan.sequence;
    agent
        .validate_conversation()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    Ok(SandboxLifecycleAgentMutation {
        expected_revision: plan.expected_revision,
        agent,
        logs: vec![AgentLogKind::StatusChanged {
            from: plan.from,
            to: plan.to,
        }],
    })
}

// formal: core — Apply the checked Agent revision and append the submitted journal entries on the same staged candidate. | HashMap and candidate State writes | Advance the checkpoint through AgentMessageCheckpoint::advance using the same predecessor and proposed Agent, then require the checked revision before append. | sandbox::store::lifecycle_write::lifecycle_agent_revision
fn write_lifecycle_agent(
    candidate: &mut State,
    change: SandboxLifecycleAgentMutation,
    at: &str,
) -> Result<(), SandboxStoreError> {
    use super::super::lifecycle_write::{lifecycle_agent_revision, LifecycleWriteRefusal};

    let id = change.agent.id.clone();
    let current = candidate.agents.get(&id);
    if let Some(checkpoint) = candidate
        .agent_message_checkpoints
        .get(&id)
        .and_then(|checkpoint| {
            current.and_then(|current| checkpoint.advance(current, &change.agent))
        })
    {
        candidate
            .agent_message_checkpoints
            .insert(id.clone(), checkpoint);
    }
    lifecycle_agent_revision(
        current.map(|row| row.revision),
        change.expected_revision,
        change.agent.revision,
    )
    .map_err(|refusal| match refusal {
        LifecycleWriteRefusal::Missing => SandboxStoreError::NotFound,
        LifecycleWriteRefusal::Conflict => SandboxStoreError::Conflict,
    })?;
    candidate.agents.insert(id.clone(), change.agent);
    append_lifecycle_agent_logs(candidate, &id, at, &change.logs)
}

// formal: blocked — Apply the checked checkpoint-and-revision plan and exact journal append on the same candidate. | HashMap and candidate State writes | The Pause-only candidate keeps the exact checkpoint advance ahead of the Agent revision and journal append. | sandbox::store::memory::lifecycle_execution_tests::pause_rollback_publication_restores_only_the_current_parked_cohort_once
fn write_pause_lifecycle_agent(
    candidate: &mut State,
    change: SandboxLifecycleAgentMutation,
    at: &str,
) -> Result<(), SandboxStoreError> {
    let id = change.agent.id.clone();
    let current = candidate.agents.get(&id);
    let checkpoint = pause_observed_pair(candidate.agent_message_checkpoints.get(&id), current)
        .and_then(|(checkpoint, current)| checkpoint.advance(current, &change.agent));
    let plan = pause_lifecycle_write(
        checkpoint,
        current.map(|row| row.revision),
        change.expected_revision,
        change.agent.revision,
    );
    if let Some(checkpoint) = plan.checkpoint {
        candidate
            .agent_message_checkpoints
            .insert(id.clone(), checkpoint);
    }
    match plan.agent {
        PauseLifecycleRevision::Missing => return Err(SandboxStoreError::NotFound),
        PauseLifecycleRevision::Conflict => return Err(SandboxStoreError::Conflict),
        PauseLifecycleRevision::Write => {}
    }
    candidate.agents.insert(id.clone(), change.agent);
    append_pause_lifecycle_agent_logs(candidate, &id, at, &change.logs)
}

fn sandbox_agent_rows(state: &State, sandbox_id: &SandboxId) -> Vec<Agent> {
    state
        .agents
        .values()
        .filter(|agent| &agent.sandbox_id == sandbox_id)
        .cloned()
        .collect()
}

fn sandbox_agent_log_rows(state: &State, sandbox_id: &SandboxId) -> Vec<(Agent, u64)> {
    sandbox_agent_rows(state, sandbox_id)
        .into_iter()
        .map(|agent| {
            let last_seq = state
                .agent_logs
                .get(&agent.id)
                .and_then(|entries| entries.last())
                .map_or(0, |entry| entry.seq);
            (agent, last_seq)
        })
        .collect()
}

// formal: core — Append the numbered plan for the supplied events starting at the actual journal length. | sandbox::store::pause_logs::pause_log_append
fn append_lifecycle_agent_logs(
    state: &mut State,
    agent_id: &AgentId,
    appended_at: &str,
    events: &[AgentLogKind],
) -> Result<(), SandboxStoreError> {
    if events.is_empty() {
        return Ok(());
    }
    let log = state.agent_logs.entry(agent_id.clone()).or_default();
    let tail = u64::try_from(log.len()).map_err(|_| SandboxStoreError::SequenceConflict)?;
    let plan = super::super::pause_logs::pause_log_append(tail, events)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    for entry in plan.entries {
        log.push(AgentLogEntry {
            agent_id: agent_id.clone(),
            seq: entry.sequence,
            appended_at: appended_at.to_owned(),
            kind: entry.event.clone(),
        });
    }
    Ok(())
}

// formal: blocked — Select the exact nonempty journal route and append plan without creating an empty map entry. | HashMap and append effects | The empty batch avoids the HashMap entry and the real log length feeds the append plan. | sandbox::store::memory::lifecycle_execution_tests::pause_rollback_publication_restores_only_the_current_parked_cohort_once
fn append_pause_lifecycle_agent_logs(
    state: &mut State,
    agent_id: &AgentId,
    appended_at: &str,
    events: &[AgentLogKind],
) -> Result<(), SandboxStoreError> {
    if matches!(pause_journal_route(events, None), PauseJournalRoute::Empty) {
        return Ok(());
    }
    let log = state.agent_logs.entry(agent_id.clone()).or_default();
    let tail = match pause_journal_route(events, Some(log.len())) {
        PauseJournalRoute::Append(tail) => tail,
        PauseJournalRoute::Empty => return Ok(()),
        PauseJournalRoute::Overflow | PauseJournalRoute::ReadLength => {
            return Err(SandboxStoreError::SequenceConflict)
        }
    };
    let plan = super::super::pause_logs::pause_log_append(tail, events)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    for entry in plan.entries {
        log.push(AgentLogEntry {
            agent_id: agent_id.clone(),
            seq: entry.sequence,
            appended_at: appended_at.to_owned(),
            kind: entry.event.clone(),
        });
    }
    Ok(())
}

fn checkpoint_key(sandbox: &Sandbox) -> (SandboxId, u64) {
    (sandbox.id.clone(), sandbox.revision)
}

#[cfg(test)]
#[path = "lifecycle_write_tests.rs"]
mod lifecycle_write_tests;
