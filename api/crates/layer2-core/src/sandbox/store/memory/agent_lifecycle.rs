use super::*;
use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope};
use crate::sandbox::lifecycle::ActiveOpLease;
use crate::sandbox::store::{
    apply_agent_connection_recovery, apply_agent_sign_in,
    validate_agent_cleanup_capacity_log_with_retry, validate_agent_work_mutation_with_sandbox,
    AgentAdmission, AgentConnectionRecoveryApplication, AgentConnectionRecoveryCandidate,
    AgentConnectionRecoveryOutcome, AgentConnectionRecoveryRequest, AgentStartupClaim,
    AgentStartupPublication, AgentStartupReady, AgentWorkClaimError, AgentWorkDiscovery,
    AgentWorkMutation, AgentWorkerStore, PendingAgentWork,
};
use crate::sandbox::{AgentStatus, WorkspaceStatus};

pub(super) mod startup;

pub(super) fn verify_startup_replay(
    state: &State,
    agent: &AgentId,
    admission: &AgentAdmission,
) -> Result<(), SandboxStoreError> {
    let Some(startup) = state.agent_startup.get(agent) else {
        let retained = state
            .agents
            .get(agent)
            .and_then(|agent| agent.conversation.first_message.as_ref());
        return if admission.first_message.as_ref().is_none_or(|expected| {
            retained.is_some_and(|first| {
                first.purpose == expected.purpose && first.payload_sha256 == expected.payload_sha256
            })
        }) {
            Ok(())
        } else {
            Err(SandboxStoreError::AgentCreationConflict)
        };
    };
    let purpose = startup
        .first_command
        .as_ref()
        .filter(|first| first.admission_key == admission.creation_key)
        .map(|first| first.input.purpose);
    if purpose != admission.first_message.as_ref().map(|first| first.purpose) {
        return Err(SandboxStoreError::AgentCreationConflict);
    }
    if let Some(first) = &startup.first_command {
        let id = &first.record.receipt.envelope.command_id;
        if state.agent_commands.get(id).map(|command| &command.receipt)
            != Some(&first.record.receipt)
        {
            return Err(SandboxStoreError::Corrupt(
                "startup command custody disagrees with admission".into(),
            ));
        }
    }
    Ok(())
}

#[async_trait]
impl AgentWorkerStore for InMemorySandboxStore {
    async fn due_in(
        &self,
        scope: &WorkScope<'_>,
        now: std::time::SystemTime,
        after: Option<&ScopedCursor<(String, AgentId)>>,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<DuePage<AgentId, (String, AgentId)>, SandboxStoreError> {
        if !(1..=MAX_PAGE_SIZE).contains(&limit)
            || after.is_some_and(|cursor| !scope.accepts_cursor(cursor))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        let now_ms = startup::millis(now);
        let now = crate::rfc3339_at(now);
        let state = self.lock();
        let mut entries: Vec<_> = state
            .agents
            .values()
            .filter(|agent| {
                startup::is_due(&state, agent, &now, now_ms)
                    && startup::includes(&state, agent, filter)
            })
            .filter_map(|agent| {
                let candidate = ScopedCandidate {
                    id: agent.id.clone(),
                    sandbox_id: agent.sandbox_id.clone(),
                    shard_id: crate::sandbox_shard_id(agent.sandbox_id.as_str()),
                    placement_revision: scope.placement_revision,
                };
                let key = (agent.work.ready_at.clone(), agent.id.clone());
                (scope.accepts(&candidate) && after.is_none_or(|cursor| key > cursor.after))
                    .then_some((key, candidate))
            })
            .collect();
        entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        let next = (entries.len() > usize::from(limit)).then(|| ScopedCursor {
            placement_revision: scope.placement_revision,
            after: entries[usize::from(limit) - 1].0.clone(),
        });
        entries.truncate(usize::from(limit));
        Ok(DuePage {
            candidates: entries
                .into_iter()
                .map(|(_, candidate)| candidate)
                .collect(),
            next,
        })
    }

    async fn claim_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: std::time::SystemTime,
        retry_revision: Option<u64>,
    ) -> Result<Option<AgentStartupClaim>, AgentWorkClaimError> {
        startup::claim(&mut self.lock(), scope, candidate, now, retry_revision)
            .map_err(AgentWorkClaimError::from)
    }

    async fn due_skills_in(
        &self,
        scope: &WorkScope<'_>,
        now: std::time::SystemTime,
        limit: u16,
        receiver_holds: &std::collections::BTreeSet<AgentId>,
    ) -> Result<Vec<ScopedCandidate<AgentId>>, SandboxStoreError> {
        if !(1..=MAX_PAGE_SIZE).contains(&limit) {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.protocol != crate::agent_ownership::PROTOCOL_VERSION {
            return Ok(Vec::new());
        }
        let now = crate::rfc3339_at(now);
        let state = self.lock();
        let mut candidates: Vec<_> = state
            .agents
            .values()
            .filter(|agent| {
                agent.status == AgentStatus::Ready
                    && agent.requested_stop_reason.is_none()
                    && !receiver_holds.contains(&agent.id)
                    && agent.work.skill_is_due(&now)
            })
            .filter_map(|agent| {
                let candidate = ScopedCandidate {
                    id: agent.id.clone(),
                    sandbox_id: agent.sandbox_id.clone(),
                    shard_id: crate::sandbox_shard_id(agent.sandbox_id.as_str()),
                    placement_revision: scope.placement_revision,
                };
                scope
                    .accepts(&candidate)
                    .then_some((&agent.work.ready_at, candidate))
            })
            .collect();
        candidates.sort_unstable_by(|(left_at, left), (right_at, right)| {
            (left_at, &left.id).cmp(&(right_at, &right.id))
        });
        Ok(candidates
            .into_iter()
            .take(usize::from(limit))
            .map(|(_, candidate)| candidate)
            .collect())
    }

    async fn claim_skill_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentId>,
        now: std::time::SystemTime,
        lease_duration: std::time::Duration,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        if !scope.accepts(candidate)
            || crate::sandbox_shard_id(candidate.sandbox_id.as_str()) != candidate.shard_id
            || scope.protocol != crate::agent_ownership::PROTOCOL_VERSION
            || scope.member_instance_id.trim().is_empty()
            || lease_duration.as_secs() == 0
        {
            return Ok(None);
        }
        let expires_at = now
            .checked_add(lease_duration)
            .ok_or(SandboxStoreError::Conflict)?;
        let now = crate::rfc3339_at(now);
        let mut state = self.lock();
        let Some(current) = state.agents.get(&candidate.id) else {
            return Ok(None);
        };
        if current.sandbox_id != candidate.sandbox_id
            || current.status != AgentStatus::Ready
            || current.requested_stop_reason.is_some()
            || !current.work.skill_is_due(&now)
        {
            return Ok(None);
        }
        let mut claimed = current.clone();
        claimed
            .work
            .claim_skill(
                scope.member_instance_id.to_owned(),
                &now,
                crate::rfc3339_at(expires_at),
            )
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let Some(sandbox) = state.sandboxes.get(&current.sandbox_id) else {
            return Ok(None);
        };
        let Some(workspace) = state.workspaces.get(&current.workspace_id) else {
            return Ok(None);
        };
        let Some(worktree) = state.worktrees.get(&current.worktree_id) else {
            return Ok(None);
        };
        if crate::sandbox::store::AgentSkillResultGuard::capture(
            &claimed, sandbox, workspace, worktree,
        )
        .is_err()
        {
            return Ok(None);
        }
        claimed.revision = claimed
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        state.agents.insert(claimed.id.clone(), claimed.clone());
        Ok(Some(claimed))
    }

    async fn startup_custody(
        &self,
        claim: &AgentStartupClaim,
        renew: Option<&ActiveOpLease>,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        let mut state = self.lock();
        let current = (|| {
            let now = startup::millis(std::time::SystemTime::now());
            if !startup::current_hierarchy(&state, claim) {
                return None;
            }
            let startup = state.agent_startup.get_mut(&claim.agent.id)?;
            let lease = startup.lease.as_mut()?;
            if !startup::lease_matches(lease, &claim.lease) || lease.lease_until_ms <= now {
                return None;
            }
            if let Some(renew) = renew {
                if renew != lease {
                    return None;
                }
                *lease = lease.renew(now)?;
            }
            Some(lease.clone())
        })();
        Ok(current)
    }

    async fn publish_startup_ready(
        &self,
        claim: &AgentStartupClaim,
        proof: &AgentStartupReady,
        appended_at: &str,
    ) -> Result<AgentStartupPublication, SandboxStoreError> {
        startup::publish(&mut self.lock(), claim, proof, appended_at)
    }

    async fn live_agent_connections(
        &self,
        request: &PageRequest,
    ) -> Result<Page<AgentConnectionRecoveryCandidate>, SandboxStoreError> {
        let values = self
            .lock()
            .agents
            .values()
            .filter_map(AgentConnectionRecoveryCandidate::from_agent)
            .map(|candidate| (candidate.agent_id.to_string(), candidate))
            .collect();
        page(values, request)
    }

    async fn live_agent_connections_in(
        &self,
        scope: &WorkScope<'_>,
        after: Option<&ScopedCursor<AgentId>>,
        limit: u16,
    ) -> Result<DuePage<AgentConnectionRecoveryCandidate, AgentId>, SandboxStoreError> {
        if after.is_some_and(|cursor| !scope.accepts_cursor(cursor)) {
            return Err(SandboxStoreError::InvalidPage);
        }
        let request = PageRequest::new(limit, after.map(|cursor| cursor.after.to_string()))
            .map_err(|_| SandboxStoreError::InvalidPage)?;
        let values = self
            .lock()
            .agents
            .values()
            .filter_map(AgentConnectionRecoveryCandidate::from_agent)
            .map(|id| ScopedCandidate {
                shard_id: crate::sandbox_shard_id(id.sandbox_id.as_str()),
                sandbox_id: id.sandbox_id.clone(),
                placement_revision: scope.placement_revision,
                id,
            })
            .filter(|candidate| scope.accepts(candidate))
            .map(|candidate| (candidate.id.agent_id.to_string(), candidate))
            .collect();
        let result = page(values, &request)?;
        Ok(DuePage {
            candidates: result.items,
            next: result.next.map(|id| ScopedCursor {
                placement_revision: scope.placement_revision,
                after: AgentId(id),
            }),
        })
    }

    async fn schedule_agent_connection_recovery_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<AgentConnectionRecoveryCandidate>,
        request: AgentConnectionRecoveryRequest,
    ) -> Result<AgentConnectionRecoveryOutcome, SandboxStoreError> {
        if !scope.accepts(candidate) || candidate.sandbox_id != candidate.id.sandbox_id {
            return Ok(AgentConnectionRecoveryOutcome::Superseded);
        }
        self.schedule_connection_recovery(request, Some(&candidate.id))
    }

    async fn schedule_agent_connection_recovery(
        &self,
        request: AgentConnectionRecoveryRequest,
    ) -> Result<AgentConnectionRecoveryOutcome, SandboxStoreError> {
        self.schedule_connection_recovery(request, None)
    }

    async fn due_agent_work_filtered(
        &self,
        now: &str,
        limit: u16,
        filter: AgentWorkDiscovery<'_>,
    ) -> Result<Vec<AgentId>, SandboxStoreError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let state = self.lock();
        let mut ids: Vec<_> = state
            .agents
            .values()
            .filter(|agent| {
                !(agent.status == AgentStatus::Starting
                    && state.agent_startup.contains_key(&agent.id))
                    && agent.work.is_due(now)
            })
            .filter(|agent| filter.startup.includes(agent))
            .filter(|agent| {
                let waits_for_receiver = match agent.status {
                    AgentStatus::Starting => agent.requested_stop_reason.is_none(),
                    AgentStatus::Ready => {
                        agent.requested_stop_reason.is_none()
                            && (agent.work.pending_skill().is_some()
                                || agent
                                    .conversation
                                    .first_message
                                    .as_ref()
                                    .is_some_and(|first| !first.is_terminal()))
                    }
                    _ => false,
                };
                !(filter.receiver_holds.contains(&agent.id) && waits_for_receiver)
            })
            .filter(|agent| {
                !filter
                    .acquisition_cooldowns
                    .and_then(|cooldowns| cooldowns.get(&agent.id))
                    .is_some_and(|work| PendingAgentWork::from_agent(agent).as_ref() == Some(work))
            })
            .map(|agent| agent.id.clone())
            .collect();
        ids.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        ids.truncate(usize::from(limit));
        Ok(ids)
    }

    async fn claim_agent_work(
        &self,
        id: &AgentId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Agent>, SandboxStoreError> {
        let mut state = self.lock();
        let Some(current) = state.agents.get(id) else {
            return Ok(None);
        };
        if current.status == AgentStatus::Starting && state.agent_startup.contains_key(id) {
            return Ok(None);
        }
        let parent = state
            .sandboxes
            .get(&current.sandbox_id)
            .ok_or(SandboxStoreError::NotFound)?;
        if !current.work.is_due(&now)
            || parent.lifecycle.checkpoint_capture.is_some()
            || (parent.status == crate::sandbox::SandboxStatus::Rotating
                && !parent.restored_connection_is_ready(current))
        {
            return Ok(None);
        }
        let mut claimed = current.clone();
        claimed
            .work
            .claim(holder.to_string(), &now, lease_expires_at)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        claimed.revision = claimed
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        state.agents.insert(id.clone(), claimed.clone());
        Ok(Some(claimed))
    }

    async fn commit_agent_work(
        &self,
        mutation: AgentWorkMutation,
    ) -> Result<(), SandboxStoreError> {
        self.commit_work(mutation, None, None)
    }

    async fn commit_agent_skill_result(
        &self,
        mutation: AgentWorkMutation,
        guard: crate::sandbox::store::AgentSkillResultGuard,
    ) -> Result<(), SandboxStoreError> {
        self.commit_work(mutation, None, Some(&guard))
    }

    async fn commit_agent_work_repeated_failure(
        &self,
        retry: crate::sandbox::store::AgentRepeatedFailure,
        _observed: Option<crate::sandbox::store::AgentRetryObservation>,
    ) -> Result<(), SandboxStoreError> {
        self.commit_work(retry.mutation, Some(&retry.marker), None)
    }
}

impl InMemorySandboxStore {
    fn schedule_connection_recovery(
        &self,
        request: AgentConnectionRecoveryRequest,
        observed: Option<&AgentConnectionRecoveryCandidate>,
    ) -> Result<AgentConnectionRecoveryOutcome, SandboxStoreError> {
        let mut state = self.lock();
        let current = state
            .agents
            .get(&request.agent_id)
            .ok_or(SandboxStoreError::NotFound)?;
        if observed.is_some_and(|candidate| {
            AgentConnectionRecoveryCandidate::from_agent(current).as_ref() != Some(candidate)
        }) {
            return Ok(AgentConnectionRecoveryOutcome::Superseded);
        }
        match apply_agent_connection_recovery(current, &request)? {
            AgentConnectionRecoveryApplication::Persist(agent) => {
                state.agents.insert(agent.id.clone(), *agent);
                Ok(AgentConnectionRecoveryOutcome::Scheduled)
            }
            AgentConnectionRecoveryApplication::Complete(outcome) => Ok(outcome),
        }
    }

    fn commit_work(
        &self,
        mutation: AgentWorkMutation,
        marker: Option<&AgentLogEntry>,
        skill_guard: Option<&crate::sandbox::store::AgentSkillResultGuard>,
    ) -> Result<(), SandboxStoreError> {
        if mutation.agent_logs.len() > MAX_AGENT_LOG_BATCH_SIZE {
            return Err(SandboxStoreError::AgentLogCapacityExceeded);
        }
        let mut state = self.lock();
        let mut candidate = state.clone();
        validate_mutation(&candidate, &mutation, marker)?;

        let current = candidate
            .agents
            .get(&mutation.agent.id)
            .ok_or(SandboxStoreError::NotFound)?;
        let sandbox = candidate
            .sandboxes
            .get(&current.sandbox_id)
            .ok_or(SandboxStoreError::NotFound)?;
        let needs_guard =
            crate::sandbox::store::requires_agent_skill_result_guard(current, &mutation);
        if needs_guard != skill_guard.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        if let Some(guard) = skill_guard {
            guard.validate(
                current,
                sandbox,
                candidate
                    .workspaces
                    .get(&current.workspace_id)
                    .ok_or(SandboxStoreError::NotFound)?,
                candidate
                    .worktrees
                    .get(&current.worktree_id)
                    .ok_or(SandboxStoreError::NotFound)?,
            )?;
        }
        if let Some(next) = apply_agent_sign_in(sandbox, current, &mutation)? {
            candidate.sandboxes.insert(next.id.clone(), next);
        }

        let agent_id = mutation.agent.id.clone();
        let sandbox_id = mutation.agent.sandbox_id.clone();
        if let Some(checkpoint) = candidate.agent_message_checkpoints.get(&agent_id) {
            let current = candidate
                .agents
                .get(&agent_id)
                .ok_or(SandboxStoreError::NotFound)?;
            if let Some(carried) = checkpoint.advance(current, &mutation.agent) {
                candidate
                    .agent_message_checkpoints
                    .insert(agent_id.clone(), carried);
            }
        }
        save_record!(
            candidate,
            agents,
            agent_id.clone(),
            mutation.expected_agent_revision,
            mutation.agent
        )?;
        if let Some(versioned) = mutation.worktree {
            let worktree_id = versioned.worktree.id.clone();
            save_record!(
                candidate,
                worktrees,
                worktree_id,
                versioned.expected_revision,
                versioned.worktree
            )?;
        }
        for kind in mutation.agent_logs {
            append_agent_log(
                &mut candidate,
                &agent_id,
                mutation.appended_at.clone(),
                kind,
            )?;
        }
        if let Some(kind) = mutation.sandbox_event {
            append_sandbox_event(&mut candidate, &sandbox_id, mutation.appended_at, kind)?;
        }
        *state = candidate;
        Ok(())
    }
}

fn validate_mutation(
    state: &State,
    mutation: &AgentWorkMutation,
    marker: Option<&AgentLogEntry>,
) -> Result<(), SandboxStoreError> {
    let current = state
        .agents
        .get(&mutation.agent.id)
        .ok_or(SandboxStoreError::NotFound)?;
    validate_agent_cleanup_capacity_log_with_retry(
        current,
        mutation,
        state
            .agent_logs
            .get(&current.id)
            .and_then(|entries| entries.last()),
        marker,
    )?;
    let current_worktree = state
        .worktrees
        .get(&current.worktree_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let actual_last_seq = state
        .agent_logs
        .get(&mutation.agent.id)
        .and_then(|entries| entries.last())
        .map_or(0, |entry| entry.seq);
    let sandbox = state
        .sandboxes
        .get(&current.sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let workspace = state
        .workspaces
        .get(&current.workspace_id)
        .ok_or(SandboxStoreError::NotFound)?;
    crate::sandbox::store::validate_agent_workspace_binding(current, mutation, sandbox, workspace)?;
    validate_agent_work_mutation_with_sandbox(
        current,
        current_worktree,
        actual_last_seq,
        mutation,
        sandbox,
    )
}

fn append_agent_log(
    state: &mut State,
    agent_id: &AgentId,
    appended_at: String,
    kind: AgentLogKind,
) -> Result<(), SandboxStoreError> {
    let log = state.agent_logs.entry(agent_id.clone()).or_default();
    let seq = u64::try_from(log.len())
        .map_err(|_| SandboxStoreError::SequenceConflict)?
        .checked_add(1)
        .ok_or(SandboxStoreError::SequenceConflict)?;
    log.push(AgentLogEntry {
        agent_id: agent_id.clone(),
        seq,
        appended_at,
        kind,
    });
    Ok(())
}
