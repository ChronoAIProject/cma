use super::*;
use crate::sandbox::store::{
    apply_agent_sign_in, validate_agent_cleanup_capacity_log_with_retry,
    validate_agent_work_mutation_with_sandbox,
};
use crate::sandbox::WorktreeStatus;

impl InMemorySandboxStore {
    pub(super) fn commit_work(
        &self,
        mut mutation: AgentWorkMutation,
        marker: Option<&AgentLogEntry>,
        skill_guard: Option<&crate::sandbox::store::AgentSkillResultGuard>,
    ) -> Result<(), SandboxStoreError> {
        if mutation.agent_logs.len() > MAX_AGENT_LOG_BATCH_SIZE {
            return Err(SandboxStoreError::AgentLogCapacityExceeded);
        }
        let mut state = self.lock();
        let mut candidate = state.clone();
        let current = candidate
            .domain
            .agents
            .get(&mutation.agent.id)
            .ok_or(SandboxStoreError::NotFound)?;
        let claimed = startup_retry_snapshot(&candidate, current, &mutation)?;
        let current = claimed.as_ref().unwrap_or(current);
        validate_mutation(&candidate, current, &mutation, marker)?;

        let sandbox = candidate
            .domain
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
                    .domain.workspaces
                    .get(&current.workspace_id)
                    .ok_or(SandboxStoreError::NotFound)?,
                candidate
                    .domain
                    .worktrees
                    .get(&current.worktree_id)
                    .ok_or(SandboxStoreError::NotFound)?,
            )?;
        }
        if let Some(next) = apply_agent_sign_in(sandbox, current, &mutation)? {
            candidate.domain.sandboxes.insert(next.id.clone(), next);
        }

        let agent_id = mutation.agent.id.clone();
        let sandbox_id = mutation.agent.sandbox_id.clone();
        if let Some(checkpoint) = candidate.agent_message_checkpoints.get(&agent_id) {
            let current = candidate
                .domain
                .agents
                .get(&agent_id)
                .ok_or(SandboxStoreError::NotFound)?;
            if let Some(carried) = checkpoint.advance(current, &mutation.agent) {
                candidate
                    .agent_message_checkpoints
                    .insert(agent_id.clone(), carried);
            }
        }
        // Keep numbered StartAgent custody in the Startup row.
        if claimed.is_some() {
            mutation.agent.hydrate_operation_lease(None);
        }
        save_record!(
            candidate.domain,
            agents,
            agent_id.clone(),
            mutation.expected_agent_revision,
            mutation.agent
        )?;
        if let Some(versioned) = mutation.worktree {
            let worktree_id = versioned.worktree.id.clone();
            save_record!(
                candidate.domain,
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

fn startup_retry_snapshot(
    state: &State,
    current: &Agent,
    mutation: &AgentWorkMutation,
) -> Result<Option<Agent>, SandboxStoreError> {
    let Some(startup) = state
        .agent_startup
        .get(&current.id)
        .filter(|_| current.status == AgentStatus::Starting)
    else {
        return Ok(None);
    };
    let lease = startup.lease.as_ref().ok_or(SandboxStoreError::Conflict)?;
    let at = work_time_ms(&mutation.appended_at)?;
    if mutation.agent.status != AgentStatus::Starting
        || current.work.attempts.checked_add(1) != Some(mutation.agent.work.attempts)
        || lease.op_kind != MajorOpKind::StartAgent
        || lease.phase != OpExecPhase::Executing
        || lease.owner_member == startup::UNCLAIMED_STARTUP
        || lease.owner_member != mutation.holder
        || lease.op_fence != mutation.fence
        || mutation.agent.operation_lease() != Some(lease)
        || at >= lease.lease_until_ms
        || at >= lease.deadline_at_ms
        || startup::hierarchy(state, current, WorktreeStatus::Creating).is_none()
    {
        return Err(SandboxStoreError::Conflict);
    }
    let mut agent = current.clone();
    agent.hydrate_operation_lease(Some(lease.clone()));
    Ok(Some(agent))
}

fn validate_mutation(
    state: &State,
    current: &Agent,
    mutation: &AgentWorkMutation,
    marker: Option<&AgentLogEntry>,
) -> Result<(), SandboxStoreError> {
    validate_agent_cleanup_capacity_log_with_retry(
        current,
        mutation,
        state
            .domain
            .agent_logs
            .get(&current.id)
            .and_then(|entries| entries.last()),
        marker,
    )?;
    let current_worktree = state
        .domain
        .worktrees
        .get(&current.worktree_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let actual_last_seq = state
        .domain
        .agent_logs
        .get(&mutation.agent.id)
        .and_then(|entries| entries.last())
        .map_or(0, |entry| entry.seq);
    let sandbox = state
        .domain
        .sandboxes
        .get(&current.sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let workspace = state
        .domain.workspaces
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
    let log = state.domain.agent_logs.entry(agent_id.clone()).or_default();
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
