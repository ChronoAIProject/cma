use super::*;
use crate::operation_keys::DeterministicKeyTree;
use crate::sandbox::lifecycle::{
    admit, ActiveOpLease, AdmissionDecision, AdmissionRequest, AdmissionState, MajorOpKind,
    OpExecPhase,
};
use crate::sandbox::store::{
    AgentControlResult, AgentControlStore, AgentControlStoreError, AgentControlTarget,
    AgentDeleteRequest, AgentStopRequest, AgentWorkMutation,
};
use crate::sandbox::{AgentStatus, AgentStopReason, SandboxStatus, WorkspaceStatus};
use layer3_adapter::wire::v4::{PurgeAgentSlotResponse, StopAgentResponse};
use std::time::{SystemTime, UNIX_EPOCH};

mod revive_interruption;

#[async_trait]
impl AgentControlStore for InMemorySandboxStore {
    async fn begin_agent_worktree_recovery(
        &self,
        id: &AgentId,
        caller: &crate::Caller,
        operation_id: &str,
        successor_id: &WorktreeId,
        now: String,
    ) -> Result<Agent, AgentControlStoreError> {
        super::agent_worktree_recovery::begin(self, id, caller, operation_id, successor_id, now)
    }

    async fn schedule_agent_stop(
        &self,
        request: AgentStopRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        stage_agent_stop(&mut self.lock(), request, false)
    }

    async fn schedule_agent_delete(
        &self,
        request: AgentDeleteRequest,
    ) -> Result<AgentControlResult, AgentControlStoreError> {
        stage_workspace_removal_delete(&mut self.lock(), request)
    }
}

pub(super) fn stage_workspace_removal_stop(
    state: &mut State,
    request: AgentStopRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    stage_agent_stop(state, request, true)
}

fn stage_agent_stop(
    state: &mut State,
    request: AgentStopRequest,
    workspace_removal: bool,
) -> Result<AgentControlResult, AgentControlStoreError> {
    let current = control_agent(state, &request.target)?.clone();

    let parent = &state.sandboxes[&current.sandbox_id];
    if current.status == AgentStatus::Stopping {
        if !has_executing_control(&current, MajorOpKind::StopAgent) {
            return Err(AgentControlStoreError::Corrupt(
                "stopping Agent lacks its admitted Stop operation".into(),
            ));
        }
        if current.requested_stop_reason.as_ref() == Some(&request.reason)
            || request.replays_retirement_stop(&current, parent)
        {
            return Ok(AgentControlResult::Existing(current));
        }
        return Err(AgentControlStoreError::StopReasonConflict);
    }

    require_exact_target(&current, &request.target)?;
    match admit(
        AdmissionState::new(parent.status),
        AdmissionRequest::StopAgent(current.status),
    ) {
        AdmissionDecision::Admit | AdmissionDecision::Preempt => {}
        AdmissionDecision::Idempotent if current.status == AgentStatus::Stopped => {
            return if current.stop_reason.as_ref() == Some(&request.reason) {
                Ok(AgentControlResult::Existing(current))
            } else {
                Err(AgentControlStoreError::StopReasonConflict)
            };
        }
        _ if workspace_removal
            && workspace_removal_allows_paused_stop(state, &current, &request) => {}
        _ => return Err(status_conflict(&current)),
    }
    if current.stop_reason.is_some()
        || current.stopped_at.is_some()
        || current.deleted_at.is_some()
        || current.requested_stop_reason.is_some()
    {
        return Err(AgentControlStoreError::Corrupt(
            "live Agent contains inconsistent Stop data".into(),
        ));
    }
    let route = format!("agent-stop-{}", request.reason.as_str());
    let lease = control_lease(state, &current, &route, MajorOpKind::StopAgent)?;
    let previous_fence = current.operation_fence();
    let mut next = current;
    next.request_stop(request.reason, request.requested_at)
        .map_err(|_| AgentControlStoreError::Conflict)?;
    next.work.next_fence = lease.op_fence + 1;
    next.hydrate_operation_lease(Some(lease));
    let interrupted = revive_interruption::stage(state, previous_fence, &next)?;
    super::startup_commands::settle_pending_startup_for_stop(state, &mut next)
        .map_err(|error| AgentControlStoreError::Corrupt(error.to_string()))?;
    revive_interruption::install(state, interrupted);
    state.agents.insert(next.id.clone(), next.clone());
    Ok(AgentControlResult::Scheduled(next))
}

/// A Workspace removal has already captured the exact children under the
/// store lock. A Paused child may enter Stop only under that live cascade.
fn workspace_removal_allows_paused_stop(
    state: &State,
    agent: &Agent,
    request: &AgentStopRequest,
) -> bool {
    if agent.status != AgentStatus::Paused
        || request.reason != AgentStopReason::Owner
        || state.sandboxes[&agent.sandbox_id].status != SandboxStatus::Active
        || state.sandboxes[&agent.sandbox_id]
            .lifecycle
            .checkpoint_capture
            .is_some()
    {
        return false;
    }
    let workspace = &state.workspaces[&agent.workspace_id];
    if workspace.status != WorkspaceStatus::Removing {
        return false;
    }
    let Some(now_ms) = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
    else {
        return false;
    };
    state
        .workspace_effects
        .get(&workspace.id)
        .is_some_and(|effect| {
            let lease = &effect.lease;
            lease.op_kind == MajorOpKind::RemoveWorkspace
                && lease.phase == OpExecPhase::Executing
                && lease.op_fence > 0
                && lease.lease_until_ms > now_ms
                && lease.deadline_at_ms > now_ms
                && effect.agents.contains(&agent.id)
                && effect.worktrees.contains(&agent.worktree_id)
                && workspace.work.lease.as_ref().is_some_and(|claim| {
                    claim.holder == lease.owner_member
                        && crate::seconds_from_rfc3339(&claim.expires_at)
                            .and_then(|seconds| i64::try_from(seconds).ok())
                            .and_then(|seconds| seconds.checked_mul(1_000))
                            .is_some_and(|expires_at| expires_at > now_ms)
                })
        })
}

pub(super) fn stage_workspace_removal_delete(
    state: &mut State,
    request: AgentDeleteRequest,
) -> Result<AgentControlResult, AgentControlStoreError> {
    let current = control_agent(state, &request.target)?.clone();
    let parent = &state.sandboxes[&current.sandbox_id];

    if current.status == AgentStatus::Deleted {
        return if current.operation_lease().is_none() {
            Ok(AgentControlResult::Existing(current))
        } else {
            Err(AgentControlStoreError::Corrupt(
                "deleted Agent still has active operation custody".into(),
            ))
        };
    }
    if current.status == AgentStatus::Deleting {
        return if has_executing_control(&current, MajorOpKind::DeleteAgent) {
            Ok(AgentControlResult::Existing(current))
        } else {
            Err(AgentControlStoreError::Corrupt(
                "deleting Agent lacks its admitted Delete operation".into(),
            ))
        };
    }
    require_exact_target(&current, &request.target)?;
    match admit(
        AdmissionState::new(parent.status),
        AdmissionRequest::DeleteAgent(current.status),
    ) {
        AdmissionDecision::Admit | AdmissionDecision::Preempt => {}
        AdmissionDecision::Idempotent if parent.status == SandboxStatus::Retiring => {
            return Ok(AgentControlResult::Existing(current));
        }
        _ => return Err(status_conflict(&current)),
    }
    if matches!(current.status, AgentStatus::Stopped | AgentStatus::Failed) {
        if let Some(lease) = current.operation_lease() {
            return Err(AgentControlStoreError::WorkConflict {
                op_kind: lease.op_kind,
            });
        }
    }
    let lease = control_lease(state, &current, "agent-delete", MajorOpKind::DeleteAgent)?;
    let previous_fence = current.operation_fence();
    let mut next = current;
    next.request_delete(request.requested_at)
        .map_err(|_| AgentControlStoreError::Conflict)?;
    next.requested_stop_reason = None;
    next.work.next_fence = lease.op_fence + 1;
    next.hydrate_operation_lease(Some(lease));
    let interrupted = revive_interruption::stage(state, previous_fence, &next)?;
    super::startup_commands::settle_pending_startup_for_stop(state, &mut next)
        .map_err(|error| AgentControlStoreError::Corrupt(error.to_string()))?;
    revive_interruption::install(state, interrupted);
    state.agents.insert(next.id.clone(), next.clone());
    Ok(AgentControlResult::Scheduled(next))
}

impl InMemorySandboxStore {
    /// Commit the projection of an authenticated Stop receipt under the same state lock.
    pub fn commit_agent_stop(
        &self,
        mutation: AgentWorkMutation,
        receipt: &StopAgentResponse,
    ) -> Result<(), SandboxStoreError> {
        self.commit_agent_control(mutation, |mutation, agent, tree, tail| {
            mutation.validate_stopped(agent, tree, tail.map_or(0, |entry| entry.seq), receipt)
        })
    }

    /// Commit the projection of an authenticated Purge receipt under the same state lock.
    pub fn commit_agent_delete(
        &self,
        mutation: AgentWorkMutation,
        receipt: &PurgeAgentSlotResponse,
    ) -> Result<(), SandboxStoreError> {
        self.commit_agent_control(mutation, |mutation, agent, tree, tail| {
            mutation.validate_deleted(agent, tree, tail.map_or(0, |entry| entry.seq), receipt)
        })
    }

    /// Apply retry timing only when the retained operation and the observed log tail still match.
    pub fn commit_agent_scoped_retry(
        &self,
        mutation: AgentWorkMutation,
        lease: &ActiveOpLease,
        observed_tail: Option<&AgentLogEntry>,
    ) -> Result<(), SandboxStoreError> {
        self.commit_agent_control(mutation, |mutation, current, _, persisted_tail| {
            let expected = AgentWorkMutation::plan_scoped_retry(
                current,
                lease,
                observed_tail,
                persisted_tail,
                &mutation.appended_at,
                &mutation.agent.work.ready_at,
            )?;
            if mutation.expected_agent_revision != expected.expected_agent_revision
                || mutation.holder != expected.holder
                || mutation.fence != expected.fence
                || mutation.agent != expected.agent
                || mutation.worktree.is_some()
                || mutation.sandbox_event.is_some()
                || !mutation.agent_logs.is_empty()
            {
                return Err(SandboxStoreError::Conflict);
            }
            Ok(())
        })
    }

    fn commit_agent_control(
        &self,
        mutation: AgentWorkMutation,
        validate: impl FnOnce(
            &AgentWorkMutation,
            &Agent,
            &Worktree,
            Option<&AgentLogEntry>,
        ) -> Result<(), SandboxStoreError>,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let id = mutation.agent.id.clone();
        let current = state.agents.get(&id).ok_or(SandboxStoreError::NotFound)?;
        validate_stored_lineage(&state, current)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let sandbox_id = current.sandbox_id.clone();
        let tree = state
            .worktrees
            .get(&current.worktree_id)
            .ok_or(SandboxStoreError::NotFound)?;
        let tail = state.agent_logs.get(&id).and_then(|log| log.last());
        validate(&mutation, current, tree, tail)?;
        let last_seq = tail.map_or(0, |entry| entry.seq);
        let checkpoint = state
            .agent_message_checkpoints
            .get(&id)
            .and_then(|previous| previous.advance(current, &mutation.agent));
        let mut next = state.clone();
        if let Some(checkpoint) = checkpoint {
            next.agent_message_checkpoints
                .insert(id.clone(), checkpoint);
        }
        if let Some(change) = mutation.worktree {
            save_record!(
                next,
                worktrees,
                change.worktree.id.clone(),
                change.expected_revision,
                change.worktree
            )?;
        }
        if let Some(event) = mutation.sandbox_event {
            append_sandbox_event(&mut next, &sandbox_id, mutation.appended_at.clone(), event)?;
        }
        next.agent_logs.entry(id.clone()).or_default().extend(
            (last_seq + 1..)
                .zip(mutation.agent_logs)
                .map(|(seq, kind)| AgentLogEntry {
                    agent_id: id.clone(),
                    seq,
                    appended_at: mutation.appended_at.clone(),
                    kind,
                }),
        );
        if current.status == AgentStatus::Deleting && mutation.agent.status == AgentStatus::Deleted
        {
            let lease = current
                .operation_lease()
                .ok_or(SandboxStoreError::Conflict)?;
            super::workspace_lifecycle::record_agent_delete_witness(
                &mut next,
                lease,
                &mutation.agent,
            )?;
        }
        save_record!(
            next,
            agents,
            id,
            mutation.expected_agent_revision,
            mutation.agent
        )?;
        *state = next;
        Ok(())
    }
}

fn control_agent<'a>(
    state: &'a State,
    target: &AgentControlTarget,
) -> Result<&'a Agent, AgentControlStoreError> {
    let agent = state
        .agents
        .get(&target.agent_id)
        .ok_or(AgentControlStoreError::NotFound)?;
    if agent.id != target.agent_id {
        return Err(AgentControlStoreError::Corrupt(
            "agent storage identity does not match its key".into(),
        ));
    }
    if agent.owner != target.owner {
        return Err(AgentControlStoreError::NotFound);
    }
    if agent.revision == 0 {
        return Err(AgentControlStoreError::Corrupt(
            "Agent revision is invalid".into(),
        ));
    }
    validate_stored_lineage(state, agent)?;
    if agent.worktree_id != target.worktree_id
        || agent.workspace_id != target.workspace_id
        || agent.sandbox_id != target.sandbox_id
    {
        return Err(AgentControlStoreError::Conflict);
    }
    Ok(agent)
}

fn require_exact_target(
    agent: &Agent,
    target: &AgentControlTarget,
) -> Result<(), AgentControlStoreError> {
    if agent.status != target.expected_status || agent.revision != target.expected_revision {
        return Err(AgentControlStoreError::Conflict);
    }
    Ok(())
}

fn validate_stored_lineage(state: &State, agent: &Agent) -> Result<(), AgentControlStoreError> {
    let worktree = state
        .worktrees
        .get(&agent.worktree_id)
        .ok_or_else(|| AgentControlStoreError::Corrupt("agent worktree is missing".into()))?;
    let workspace = state
        .workspaces
        .get(&agent.workspace_id)
        .ok_or_else(|| AgentControlStoreError::Corrupt("agent workspace is missing".into()))?;
    let sandbox = state
        .sandboxes
        .get(&agent.sandbox_id)
        .ok_or_else(|| AgentControlStoreError::Corrupt("agent sandbox is missing".into()))?;
    if worktree.id != agent.worktree_id
        || worktree.agent_id.as_ref() != Some(&agent.id)
        || worktree.workspace_id != agent.workspace_id
        || worktree.sandbox_id != agent.sandbox_id
        || worktree.owner != agent.owner
        || workspace.id != agent.workspace_id
        || workspace.sandbox_id != agent.sandbox_id
        || workspace.owner != agent.owner
        || sandbox.id != agent.sandbox_id
        || sandbox.owner != agent.owner
    {
        return Err(AgentControlStoreError::Corrupt(
            "agent lineage does not match its parents".into(),
        ));
    }
    Ok(())
}

fn status_conflict(agent: &Agent) -> AgentControlStoreError {
    AgentControlStoreError::StatusConflict {
        status: agent.status,
    }
}

fn has_executing_control(agent: &Agent, kind: MajorOpKind) -> bool {
    agent.operation_lease().is_some_and(|lease| {
        lease.op_kind == kind && lease.phase == OpExecPhase::Executing && lease.op_fence > 0
    })
}

fn control_lease(
    state: &State,
    agent: &Agent,
    route: &str,
    kind: MajorOpKind,
) -> Result<ActiveOpLease, AgentControlStoreError> {
    let identity = DeterministicKeyTree::ingress_scope_key(
        agent.owner.as_str(),
        route,
        &format!("{}:{}", agent.id, agent.revision),
    );
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_millis()).ok())
        .ok_or(AgentControlStoreError::Conflict)?;
    let startup = state
        .agent_startup
        .get(&agent.id)
        .and_then(|startup| startup.lease.as_ref());
    let previous = agent
        .operation_lease()
        .into_iter()
        .chain(startup)
        .max_by_key(|lease| lease.op_fence);
    let mut lease = ActiveOpLease::successor(
        previous,
        format!("ctl_{identity}"),
        kind,
        "unclaimed".into(),
        now_ms,
    )
    .ok_or(AgentControlStoreError::Conflict)?;
    lease.op_fence = agent
        .work
        .control_fence(lease.op_fence)
        .ok_or(AgentControlStoreError::Conflict)?;
    lease.lease_until_ms = now_ms;
    Ok(lease)
}
