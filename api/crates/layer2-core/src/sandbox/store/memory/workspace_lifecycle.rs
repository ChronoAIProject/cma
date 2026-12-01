use super::super::workspace_worker::{WorkspaceDueKey, WorkspaceDuePage};
use super::super::{WorkspaceDirectoryRemoval, WorkspaceEffectState, WorkspaceEffectTarget};
use super::*;
use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope, PROTOCOL_VERSION};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    AgentStatus, SandboxReviveCause, TypedFailure, WorkspaceOrigin, WorkspaceStatus,
    WorkspaceWorkStep, WorktreeStatus,
};

#[async_trait]
impl WorkspaceAdmissionStore for InMemorySandboxStore {
    async fn admit_workspace(
        &self,
        admission: WorkspaceAdmission,
    ) -> Result<WorkspaceAdmissionResult, SandboxStoreError> {
        let mut state = self.lock();
        if let Some(fence) = &admission.binding {
            let binding = state
                .bindings
                .get(&fence.binding_id)
                .ok_or(SandboxStoreError::Conflict)?;
            fence.require_workspace(binding, &admission.workspace)?;
        }
        let cause = admission.admission_cause();
        let workspace = admission.workspace;
        let sandbox = state
            .sandboxes
            .get(&workspace.sandbox_id)
            .ok_or(SandboxStoreError::SandboxNotReady)?;
        if !admission.kind.accepts(sandbox) {
            return Err(SandboxStoreError::SandboxNotReady);
        }
        workspace
            .validate_for_admission(sandbox, sandbox.status)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        validate_fresh(&workspace, admission.kind)?;
        if !workspace.origin_matches_sandbox_profile(sandbox) {
            return Err(SandboxStoreError::WorkspaceOriginConflict);
        }

        if admission.kind != WorkspaceAdmissionKind::Manual {
            if let Some(existing) = state.workspaces.values().find(|stored| {
                stored.sandbox_id == workspace.sandbox_id && stored.origin == workspace.origin
            }) {
                if same_profile_origin(existing, &workspace) {
                    return Ok(WorkspaceAdmissionResult::Existing(existing.clone()));
                }
                return Err(SandboxStoreError::WorkspaceOriginConflict);
            }
        }
        super::admission::require_operator_open(&state, cause)?;
        if state.workspaces.contains_key(&workspace.id) {
            return Err(SandboxStoreError::Duplicate);
        }
        if state.workspaces.values().any(|stored| {
            stored.sandbox_id == workspace.sandbox_id
                && stored.name == workspace.name
                && reserves_workspace_name(stored)
        }) {
            return Err(SandboxStoreError::WorkspaceNameConflict);
        }
        let live = state
            .workspaces
            .values()
            .filter(|stored| {
                stored.sandbox_id == workspace.sandbox_id && reserves_workspace_name(stored)
            })
            .count();
        if live >= usize::from(sandbox.limits.max_workspaces) {
            return Err(SandboxStoreError::WorkspaceLimitReached {
                limit: sandbox.limits.max_workspaces,
                live: u8::try_from(live).unwrap_or(u8::MAX),
            });
        }

        let mut candidate = state.clone();
        if admission.kind != WorkspaceAdmissionKind::SandboxProfile {
            let mut next_sandbox = sandbox.clone();
            let cause = match admission.kind {
                WorkspaceAdmissionKind::Trigger => SandboxReviveCause::TriggerLaunch,
                _ => SandboxReviveCause::WorkspaceCreation,
            };
            let event = next_sandbox
                .record_creation_admission(cause, admission.event_at.clone())
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            candidate
                .sandboxes
                .insert(next_sandbox.id.clone(), next_sandbox);
            if let Some(event) = event {
                append_sandbox_event(
                    &mut candidate,
                    &workspace.sandbox_id,
                    admission.event_at.clone(),
                    event,
                )?;
            }
        }
        let id = workspace.id.clone();
        let sandbox_id = workspace.sandbox_id.clone();
        let effect = WorkspaceEffectState::admitted(
            None,
            &workspace,
            MajorOpKind::CreateWorkspace,
            workspace_timestamp_ms(&admission.event_at)?,
        )?;
        create_record!(candidate, workspaces, id.clone(), workspace.clone())?;
        candidate.workspace_effects.insert(id.clone(), effect);
        append_sandbox_event(
            &mut candidate,
            &sandbox_id,
            admission.event_at,
            SandboxEventKind::WorkspaceCreated { workspace_id: id },
        )?;
        *state = candidate;
        Ok(WorkspaceAdmissionResult::Created(workspace))
    }

    async fn begin_workspace_prepare_recovery(
        &self,
        id: &WorkspaceId,
        caller: &crate::Caller,
        operation_id: &str,
        _now: String,
    ) -> Result<Workspace, SandboxStoreError> {
        let state = self.lock();
        let workspace = state
            .workspaces
            .get(id)
            .ok_or(SandboxStoreError::NotFound)?;
        workspace
            .prepare_recovery_replay(caller, operation_id)?
            .ok_or(SandboxStoreError::WorkspaceRecoveryConflict)?;
        Ok(workspace.clone())
    }

    async fn begin_workspace_removal(
        &self,
        id: &WorkspaceId,
        owner: &SubjectId,
        now: String,
    ) -> Result<Workspace, SandboxStoreError> {
        let mut state = self.lock();
        let current = state
            .workspaces
            .get(id)
            .filter(|workspace| &workspace.owner == owner)
            .cloned()
            .ok_or(SandboxStoreError::NotFound)?;
        if current.status == WorkspaceStatus::Removed {
            return Ok(current);
        }
        let parent = state
            .sandboxes
            .get(&current.sandbox_id)
            .ok_or(SandboxStoreError::SandboxNotReady)?;
        if parent.owner != *owner {
            return Err(SandboxStoreError::SandboxNotReady);
        }
        let offline = matches!(
            parent.status,
            SandboxStatus::Paused | SandboxStatus::Retired
        );
        if current.status == WorkspaceStatus::Removing && !offline {
            return Ok(current);
        }
        if parent.status == SandboxStatus::Pausing {
            return Err(SandboxStoreError::WorkspaceRemovalSandboxPaused);
        }
        if parent.lifecycle.checkpoint_capture.is_some() || parent.status == SandboxStatus::Rotating
        {
            return Err(SandboxStoreError::SandboxNotReady);
        }
        if state.agents.values().any(|agent| {
            agent.workspace_id == current.id
                && (agent.owner != current.owner || agent.sandbox_id != current.sandbox_id)
        }) || state.worktrees.values().any(|worktree| {
            worktree.workspace_id == current.id
                && (worktree.owner != current.owner || worktree.sandbox_id != current.sandbox_id)
        }) {
            return Err(SandboxStoreError::Corrupt(
                "workspace child lineage is inconsistent".into(),
            ));
        }
        if current.status == WorkspaceStatus::Removing {
            return settle_offline_memory(&mut state, &current, &now);
        }
        let mut next = current;
        next.transition(WorkspaceStatus::Removing, now.clone(), None)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        next.work.schedule(WorkspaceWorkStep::Remove, now.clone());
        let mut effect = WorkspaceEffectState::admitted(
            state.workspace_effects.get(id),
            &next,
            MajorOpKind::RemoveWorkspace,
            workspace_timestamp_ms(&now)?,
        )?;
        (effect.agents, effect.worktrees) = workspace_victims(&state, &next);
        if offline && (!offline_parent(parent) || !victims_are_terminal(&state, &next, &effect)) {
            return Err(SandboxStoreError::SandboxNotReady);
        }
        let mut candidate = state.clone();
        candidate.workspace_effects.insert(id.clone(), effect);
        candidate.workspaces.insert(id.clone(), next.clone());
        if offline {
            next = settle_offline_memory(&mut candidate, &next, &now)?;
        }
        *state = candidate;
        Ok(next)
    }
}

#[async_trait]
impl WorkspaceWorkerStore for InMemorySandboxStore {
    async fn workspace_operation(
        &self,
        claimed: &Workspace,
    ) -> Result<(ActiveOpLease, u64), SandboxStoreError> {
        let state = self.lock();
        let now = workspace_clock_ms()?;
        let effect = check_memory_claim(&state, claimed, now)?;
        Ok((effect.lease.clone(), effect.originating_fence))
    }

    async fn workspace_removal_agents(
        &self,
        claimed: &Workspace,
    ) -> Result<Vec<Agent>, SandboxStoreError> {
        let state = self.lock();
        let effect = check_memory_claim(&state, claimed, workspace_clock_ms()?)?;
        let (agents, worktrees) = workspace_victims(&state, claimed);
        if effect.lease.op_kind != MajorOpKind::RemoveWorkspace
            || agents != effect.agents
            || worktrees != effect.worktrees
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(effect
            .agents
            .iter()
            .map(|id| state.agents[id].clone())
            .collect())
    }

    async fn settle_offline_workspace_work(
        &self,
        claimed: &Workspace,
        at: String,
    ) -> Result<bool, SandboxStoreError> {
        let mut state = self.lock();
        check_memory_claim(&state, claimed, workspace_clock_ms()?)?;
        match settle_offline_memory(&mut state, claimed, &at) {
            Ok(workspace) => Ok(workspace.status == WorkspaceStatus::Removed),
            Err(SandboxStoreError::SandboxNotReady) => Ok(false),
            Err(error) => Err(error),
        }
    }

    async fn fence_expired_workspace_effect(
        &self,
        claimed: &Workspace,
        lease: &ActiveOpLease,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let now = workspace_clock_ms()?;
        check_memory_operation(&state, claimed, lease, now)?;
        if lease.phase != OpExecPhase::Executing || now < lease.deadline_at_ms {
            return Err(SandboxStoreError::Conflict);
        }
        state
            .workspace_effects
            .get_mut(&claimed.id)
            .ok_or(SandboxStoreError::Conflict)?
            .lease
            .phase = OpExecPhase::FencingRollback;
        Ok(())
    }

    async fn pin_workspace_effect_target(
        &self,
        claimed: &Workspace,
        lease: &ActiveOpLease,
        parent: &Sandbox,
        removal_agents: &[Agent],
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let now = workspace_clock_ms()?;
        let effect = check_memory_operation(&state, claimed, lease, now)?;
        let target = memory_target(&state, claimed, parent)?;
        match &effect.target {
            Some(pinned) if pinned == &target => {}
            None if lease.phase == OpExecPhase::Executing && now < lease.deadline_at_ms => {}
            _ => return Err(SandboxStoreError::Conflict),
        }
        if lease.op_kind == MajorOpKind::RemoveWorkspace {
            let mut ids: Vec<_> = removal_agents
                .iter()
                .map(|agent| agent.id.clone())
                .collect();
            ids.sort_unstable();
            if ids != effect.agents || !victims_are_terminal(&state, claimed, effect) {
                return Err(SandboxStoreError::Conflict);
            }
        }
        state
            .workspace_effects
            .get_mut(&claimed.id)
            .ok_or(SandboxStoreError::Conflict)?
            .target = Some(target);
        Ok(())
    }

    async fn publish_workspace_initialization(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        initialized: Workspace,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        let mut state = self.lock();
        let now = workspace_clock_ms()?;
        authorize_memory_publication(&state, claimed, parent, lease, now)?;
        if lease.op_kind != MajorOpKind::CreateWorkspace
            || lease.phase != OpExecPhase::Executing
            || now >= lease.deadline_at_ms
            || initialized.id != claimed.id
            || initialized.owner != claimed.owner
            || initialized.sandbox_id != claimed.sandbox_id
            || initialized.name != claimed.name
            || initialized.path != claimed.path
            || initialized.revision != claimed.revision
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut next = claimed.clone();
        next.source = initialized.source;
        let resolved_commit = initialized
            .resolved_commit
            .ok_or(SandboxStoreError::Conflict)?;
        next.record_resolved_commit(resolved_commit)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let resolved_commit = next
            .resolved_commit
            .clone()
            .ok_or(SandboxStoreError::Conflict)?;
        finish_memory_effect(
            &mut state,
            next,
            WorkspaceStatus::Ready,
            None,
            at,
            SandboxEventKind::WorkspaceReady {
                workspace_id: claimed.id.clone(),
                resolved_commit,
            },
        )
    }

    async fn publish_workspace_initialization_discard(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        let mut state = self.lock();
        authorize_memory_publication(&state, claimed, parent, lease, workspace_clock_ms()?)?;
        if lease.op_kind != MajorOpKind::CreateWorkspace {
            return Err(SandboxStoreError::Conflict);
        }
        let failure = TypedFailure {
            class: "workspace_initialize_discarded".into(),
            detail: "runtime confirmed Workspace initialization was discarded".into(),
        };
        finish_memory_effect(
            &mut state,
            claimed.clone(),
            WorkspaceStatus::Failed,
            Some(failure.clone()),
            at,
            SandboxEventKind::WorkspaceFailed {
                workspace_id: claimed.id.clone(),
                failure,
            },
        )
    }

    async fn publish_workspace_removal(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        let mut state = self.lock();
        let now = workspace_clock_ms()?;
        let effect = authorize_memory_publication(&state, claimed, parent, lease, now)?;
        if lease.op_kind != MajorOpKind::RemoveWorkspace
            || (lease.phase == OpExecPhase::Executing && now >= lease.deadline_at_ms)
            || !victims_are_terminal(&state, claimed, effect)
        {
            return Err(SandboxStoreError::Conflict);
        }
        finish_memory_removal(&mut state, claimed, at)
    }

    async fn due_workspace_work_in(
        &self,
        scope: &WorkScope<'_>,
        now: &str,
        after: Option<&ScopedCursor<(String, WorkspaceId)>>,
        limit: u16,
    ) -> Result<DuePage<Workspace, (String, WorkspaceId)>, SandboxStoreError> {
        if limit == 0
            || limit > MAX_PAGE_SIZE
            || after.is_some_and(|key| !scope.accepts_cursor(key))
        {
            return Err(SandboxStoreError::InvalidPage);
        }
        if scope.protocol != PROTOCOL_VERSION {
            return Err(SandboxStoreError::Conflict);
        }
        let mut candidates = self
            .lock()
            .workspaces
            .values()
            .filter(|workspace| {
                workspace.work.is_due(now)
                    && after.is_none_or(|key| {
                        (&workspace.work.ready_at, &workspace.id) > (&key.after.0, &key.after.1)
                    })
            })
            .filter_map(|workspace| {
                let shard_id = crate::sandbox_shard_id(workspace.sandbox_id.as_str());
                scope.buckets.binary_search(&shard_id).ok()?;
                Some(ScopedCandidate {
                    id: workspace.clone(),
                    sandbox_id: workspace.sandbox_id.clone(),
                    shard_id,
                    placement_revision: scope.placement_revision,
                })
            })
            .collect::<Vec<_>>();
        candidates.sort_unstable_by(|a, b| {
            (&a.id.work.ready_at, &a.id.id).cmp(&(&b.id.work.ready_at, &b.id.id))
        });
        candidates.truncate(usize::from(limit));
        let next = candidates
            .last()
            .filter(|_| candidates.len() == usize::from(limit))
            .map(|row| ScopedCursor {
                placement_revision: scope.placement_revision,
                after: (row.id.work.ready_at.clone(), row.id.id.clone()),
            });
        Ok(DuePage { candidates, next })
    }

    async fn claim_workspace_work_in(
        &self,
        scope: &WorkScope<'_>,
        candidate: &ScopedCandidate<Workspace>,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        if scope.protocol != PROTOCOL_VERSION
            || !scope.accepts(candidate)
            || candidate.sandbox_id != candidate.id.sandbox_id
        {
            return Ok(None);
        }
        self.claim_workspace(
            &candidate.id.id,
            Some(&candidate.id),
            scope.member_instance_id,
            &now,
            lease_expires_at,
        )
    }

    async fn due_workspace_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<WorkspaceId>, SandboxStoreError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let mut ids: Vec<_> = self
            .lock()
            .workspaces
            .values()
            .filter(|workspace| workspace.work.is_due(now))
            .map(|workspace| workspace.id.clone())
            .collect();
        ids.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        ids.truncate(usize::from(limit));
        Ok(ids)
    }

    async fn due_workspace_work_after(
        &self,
        now: &str,
        after: Option<&WorkspaceDueKey>,
        limit: u16,
    ) -> Result<WorkspaceDuePage, SandboxStoreError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let mut keys = self
            .lock()
            .workspaces
            .values()
            .filter(|workspace| {
                workspace.work.is_due(now)
                    && after.is_none_or(|key| {
                        (&workspace.work.ready_at, &workspace.id) > (&key.0, &key.1)
                    })
            })
            .map(|workspace| (workspace.work.ready_at.clone(), workspace.id.clone()))
            .collect::<Vec<_>>();
        keys.sort_unstable();
        keys.truncate(usize::from(limit));
        let next = keys
            .last()
            .filter(|_| keys.len() == usize::from(limit))
            .cloned();
        Ok((keys.into_iter().map(|(_, id)| id).collect(), next))
    }

    async fn renew_workspace_authority(
        &self,
        claimed: &Workspace,
        now: &str,
        requested_until: &str,
    ) -> Result<Option<super::super::WorkLeaseGrant>, SandboxStoreError> {
        self.renew_workspace_work(claimed, now, requested_until)
            .await?
            .map(|until| super::super::WorkLeaseGrant::at(until, now))
            .transpose()
    }

    async fn renew_workspace_work(
        &self,
        claimed: &Workspace,
        now: &str,
        requested_until: &str,
    ) -> Result<Option<String>, SandboxStoreError> {
        let Some(original) = &claimed.work.lease else {
            return Err(SandboxStoreError::Conflict);
        };
        let until = super::super::work_lease::renewal_deadline(now, requested_until)?;
        let mut state = self.lock();
        let Some(current) = state.workspaces.get(&claimed.id) else {
            return Ok(None);
        };
        let parent = state
            .sandboxes
            .get(&current.sandbox_id)
            .ok_or(SandboxStoreError::NotFound)?;
        if parent.owner != current.owner
            || parent.retirement_archive_pending()
            || parent.lifecycle.checkpoint_capture.is_some()
            || parent.status == SandboxStatus::Rotating
            || (parent.defers_lifecycle_workspace(current)
                && !current.profile_bootstrap_is_ready(parent))
        {
            return Ok(None);
        }
        if current.work.step != claimed.work.step
            || current.owner != claimed.owner
            || current.sandbox_id != claimed.sandbox_id
        {
            return Ok(None);
        }
        let Some(lease) = current.work.lease.as_ref().filter(|lease| {
            lease.holder == original.holder
                && lease.fence == original.fence
                && lease.expires_at.as_str() > now
        }) else {
            return Ok(None);
        };
        let mut expires_at = lease.expires_at.clone().max(until);
        let now_ms = workspace_timestamp_ms(now)?;
        let renewed = match (
            workspace_effect_kind(current),
            state.workspace_effects.get(&claimed.id),
        ) {
            (Some(kind), Some(effect))
                if effect.lease.op_kind == kind && effect.lease.owner_member == original.holder =>
            {
                let Some(renewed) = effect.lease.renew(now_ms) else {
                    return Ok(None);
                };
                let seconds = u64::try_from(renewed.lease_until_ms / 1_000)
                    .map_err(|_| SandboxStoreError::Conflict)?;
                let operation_until = std::time::SystemTime::UNIX_EPOCH
                    .checked_add(std::time::Duration::from_secs(seconds))
                    .ok_or(SandboxStoreError::Conflict)?;
                expires_at = expires_at.min(crate::rfc3339_at(operation_until));
                Some(renewed)
            }
            (None, None) => None,
            _ => return Ok(None),
        };
        // Validate before mutating either lease so a refused grant leaves both intact.
        if renewed.is_some() {
            super::super::WorkLeaseGrant::at(expires_at.clone(), now)?;
        }
        let current = state
            .workspaces
            .get_mut(&claimed.id)
            .ok_or(SandboxStoreError::Conflict)?;
        current
            .work
            .lease
            .as_mut()
            .ok_or(SandboxStoreError::Conflict)?
            .expires_at = expires_at.clone();
        if let Some(renewed) = renewed {
            state
                .workspace_effects
                .get_mut(&claimed.id)
                .expect("operation was read under the same lock")
                .lease = renewed;
        }
        Ok(Some(expires_at))
    }

    async fn claim_workspace_work(
        &self,
        id: &WorkspaceId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        self.claim_workspace(id, None, holder, &now, lease_expires_at)
    }
}

impl InMemorySandboxStore {
    /// Read incarnation-bound removals for the Sandbox's current retained home.
    pub fn pending_workspace_removal_paths(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Vec<(String, String)>, SandboxStoreError> {
        let state = self.lock();
        let current = state
            .sandboxes
            .get(&sandbox.id)
            .filter(|current| {
                current.owner == sandbox.owner
                    && current.revision == sandbox.revision
                    && current.status == sandbox.status
                    && current.lifecycle.home == sandbox.lifecycle.home
                    && current.status != SandboxStatus::Retired
            })
            .ok_or(SandboxStoreError::Conflict)?;
        let home_identity = retained_home_identity(current)?;
        let mut paths = Vec::new();
        for (id, effect) in &state.workspace_effects {
            if let Some(removal) = effect.directory_removal.as_ref().filter(|removal| {
                removal.home_identity == home_identity
                    && state.workspaces.get(id).is_some_and(|workspace| {
                        workspace.sandbox_id == current.id && workspace.owner == current.owner
                    })
            }) {
                paths.extend(removal.paths.iter().cloned());
            }
        }
        paths.sort_unstable();
        paths.dedup();
        Ok(paths)
    }

    fn claim_workspace(
        &self,
        id: &WorkspaceId,
        expected: Option<&Workspace>,
        holder: &str,
        now: &str,
        lease_expires_at: String,
    ) -> Result<Option<Workspace>, SandboxStoreError> {
        let mut state = self.lock();
        let Some(current) = state.workspaces.get(id) else {
            return Ok(None);
        };
        let parent = state
            .sandboxes
            .get(&current.sandbox_id)
            .ok_or(SandboxStoreError::NotFound)?;
        if expected.is_some_and(|expected| expected != current)
            || parent.owner != current.owner
            || parent.retirement_archive_pending()
            || !current.work.is_due(now)
            || parent.lifecycle.checkpoint_capture.is_some()
            || (parent.defers_lifecycle_workspace(current)
                && !current.profile_bootstrap_is_ready(parent))
            || parent.status == SandboxStatus::Rotating
        {
            return Ok(None);
        }
        let mut claimed = current.clone();
        let now_ms = workspace_timestamp_ms(now)?;
        let Some(kind) = workspace_effect_kind(current) else {
            return Ok(None);
        };
        let mut effect = match state.workspace_effects.get(id) {
            Some(effect) if effect.lease.op_kind == kind => effect.clone(),
            None if kind == MajorOpKind::CreateWorkspace
                && current.work.step == WorkspaceWorkStep::Prepare
                && current.work.next_fence == 1
                && current.work.attempts == 0
                && current.work.prepare_recovery.is_none()
                && current.resolved_commit.is_none() =>
            {
                let mut effect = WorkspaceEffectState::admitted(None, current, kind, now_ms)?;
                effect.lease =
                    ActiveOpLease::successor(None, effect.lease.op_id, kind, holder.into(), now_ms)
                        .ok_or(SandboxStoreError::Conflict)?;
                effect
            }
            _ => return Ok(None),
        };
        if effect.lease.lease_until_ms <= now_ms {
            effect.lease = if effect.lease.owner_member == holder {
                effect.lease.reacquire_expired(now_ms)
            } else {
                effect.lease.take_over(holder.into(), now_ms)
            }
            .ok_or(SandboxStoreError::Conflict)?;
        } else if effect.lease.owner_member != holder {
            return Ok(None);
        }
        claimed
            .work
            .claim(holder.to_string(), now, lease_expires_at)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        claimed.revision = claimed
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        state.workspaces.insert(id.clone(), claimed.clone());
        state.workspace_effects.insert(id.clone(), effect);
        Ok(Some(claimed))
    }
}

fn validate_fresh(
    workspace: &Workspace,
    kind: WorkspaceAdmissionKind,
) -> Result<(), SandboxStoreError> {
    let origin_matches = matches!(
        (&workspace.origin, kind),
        (WorkspaceOrigin::Manual, WorkspaceAdmissionKind::Manual)
            | (
                WorkspaceOrigin::Lifecycle { .. },
                WorkspaceAdmissionKind::Lifecycle
            )
            | (
                WorkspaceOrigin::SandboxProfile { .. },
                WorkspaceAdmissionKind::SandboxProfile
            )
            | (
                WorkspaceOrigin::Trigger { .. },
                WorkspaceAdmissionKind::Trigger
            )
    );
    if !origin_matches
        || workspace.revision != 1
        || workspace.status != WorkspaceStatus::Preparing
        || workspace.work.step != WorkspaceWorkStep::Prepare
        || workspace.resolved_commit.is_some()
        || workspace.ready_at.is_some()
        || workspace.failed.is_some()
        || workspace.removed_at.is_some()
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "workspace admission is not a fresh preparing aggregate",
        ));
    }
    Ok(())
}

fn same_profile_origin(existing: &Workspace, candidate: &Workspace) -> bool {
    existing.owner == candidate.owner
        && existing.profile.id == candidate.profile.id
        && existing.profile.revision == candidate.profile.revision
        && existing.profile.digest == candidate.profile.digest
}

fn workspace_timestamp_ms(at: &str) -> Result<i64, SandboxStoreError> {
    crate::seconds_from_rfc3339(at)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| seconds.checked_mul(1_000))
        .ok_or(SandboxStoreError::Conflict)
}

fn workspace_clock_ms() -> Result<i64, SandboxStoreError> {
    let elapsed = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .map_err(|_| SandboxStoreError::Conflict)?;
    i64::try_from(elapsed.as_millis()).map_err(|_| SandboxStoreError::Conflict)
}

fn reserves_workspace_name(workspace: &Workspace) -> bool {
    workspace.removed_at.is_none()
        && !workspace.failed.as_ref().is_some_and(|failure| {
            workspace.status == WorkspaceStatus::Failed
                && failure.class == "workspace_initialize_discarded"
        })
}

fn workspace_effect_kind(workspace: &Workspace) -> Option<MajorOpKind> {
    match workspace.status {
        WorkspaceStatus::Preparing => Some(MajorOpKind::CreateWorkspace),
        WorkspaceStatus::Removing => Some(MajorOpKind::RemoveWorkspace),
        _ => None,
    }
}

fn check_memory_claim<'a>(
    state: &'a State,
    claimed: &Workspace,
    now: i64,
) -> Result<&'a WorkspaceEffectState, SandboxStoreError> {
    let effect = state
        .workspace_effects
        .get(&claimed.id)
        .ok_or(SandboxStoreError::Conflict)?;
    let current = state
        .workspaces
        .get(&claimed.id)
        .ok_or(SandboxStoreError::NotFound)?;
    let work = current
        .work
        .lease
        .as_ref()
        .ok_or(SandboxStoreError::Conflict)?;
    if !super::super::workspace_content_matches(Some(current), claimed)
        || workspace_timestamp_ms(&work.expires_at)? <= now
        || effect.lease.owner_member != work.holder
        || effect.lease.lease_until_ms <= now
        || Some(effect.lease.op_kind) != workspace_effect_kind(current)
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(effect)
}

fn check_memory_operation<'a>(
    state: &'a State,
    claimed: &Workspace,
    lease: &ActiveOpLease,
    now: i64,
) -> Result<&'a WorkspaceEffectState, SandboxStoreError> {
    let effect = check_memory_claim(state, claimed, now)?;
    let current = &effect.lease;
    if current.op_id != lease.op_id
        || current.op_fence != lease.op_fence
        || current.owner_member != lease.owner_member
        || current.op_kind != lease.op_kind
        || current.phase != lease.phase
        || current.deadline_at_ms != lease.deadline_at_ms
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(effect)
}

fn memory_target(
    state: &State,
    workspace: &Workspace,
    parent: &Sandbox,
) -> Result<WorkspaceEffectTarget, SandboxStoreError> {
    let actual = state
        .sandboxes
        .get(&workspace.sandbox_id)
        .ok_or(SandboxStoreError::NotFound)?;
    let target = WorkspaceEffectTarget::from_parent(workspace, actual)?;
    if actual.revision != parent.revision
        || WorkspaceEffectTarget::from_parent(workspace, parent)? != target
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(target)
}

fn authorize_memory_publication<'a>(
    state: &'a State,
    workspace: &Workspace,
    parent: &Sandbox,
    lease: &ActiveOpLease,
    now: i64,
) -> Result<&'a WorkspaceEffectState, SandboxStoreError> {
    let effect = check_memory_operation(state, workspace, lease, now)?;
    if effect.target.as_ref() != Some(&memory_target(state, workspace, parent)?) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(effect)
}

fn workspace_victims(state: &State, workspace: &Workspace) -> (Vec<AgentId>, Vec<WorktreeId>) {
    let mut agents = state
        .agents
        .values()
        .filter(|agent| agent.workspace_id == workspace.id)
        .map(|agent| agent.id.clone())
        .collect::<Vec<_>>();
    let mut worktrees = state
        .worktrees
        .values()
        .filter(|worktree| worktree.workspace_id == workspace.id)
        .map(|worktree| worktree.id.clone())
        .collect::<Vec<_>>();
    agents.sort_unstable();
    worktrees.sort_unstable();
    (agents, worktrees)
}

fn victims_are_terminal(
    state: &State,
    workspace: &Workspace,
    effect: &WorkspaceEffectState,
) -> bool {
    let (agents, worktrees) = workspace_victims(state, workspace);
    agents == effect.agents
        && worktrees == effect.worktrees
        && agents.iter().all(|id| {
            state.agents.get(id).is_some_and(|agent| {
                agent.sandbox_id == workspace.sandbox_id
                    && agent.owner == workspace.owner
                    && agent.status == AgentStatus::Deleted
            })
        })
        && worktrees.iter().all(|id| {
            state.worktrees.get(id).is_some_and(|worktree| {
                worktree.sandbox_id == workspace.sandbox_id
                    && worktree.owner == workspace.owner
                    && worktree.status == WorktreeStatus::Removed
            })
        })
}

fn offline_parent(parent: &Sandbox) -> bool {
    if parent.runtime.is_some()
        || parent.lifecycle.operation.is_some()
        || parent.lifecycle.runtime_provision.is_some()
        || parent.lifecycle.checkpoint_capture.is_some()
        || parent.retirement_archive_pending()
    {
        return false;
    }
    match parent.status {
        SandboxStatus::Paused => parent
            .lifecycle
            .home
            .as_ref()
            .is_some_and(|home| home.attachment().is_some()),
        SandboxStatus::Retired => parent.retired_at.is_some() && parent.validate().is_ok(),
        _ => false,
    }
}

fn settle_offline_memory(
    state: &mut State,
    workspace: &Workspace,
    at: &str,
) -> Result<Workspace, SandboxStoreError> {
    let parent = state
        .sandboxes
        .get(&workspace.sandbox_id)
        .ok_or(SandboxStoreError::SandboxNotReady)?;
    if parent.owner != workspace.owner || !offline_parent(parent) {
        return Err(SandboxStoreError::SandboxNotReady);
    }
    let effect = state
        .workspace_effects
        .get(&workspace.id)
        .ok_or(SandboxStoreError::Conflict)?;
    if workspace.status != WorkspaceStatus::Removing
        || effect.lease.op_kind != MajorOpKind::RemoveWorkspace
        || !victims_are_terminal(state, workspace, effect)
    {
        return Err(SandboxStoreError::Conflict);
    }
    if parent.status == SandboxStatus::Retired {
        return finish_memory_removal(state, workspace, at);
    }
    let directory_removal = WorkspaceDirectoryRemoval {
        home_identity: retained_home_identity(parent)?,
        paths: workspace.removal_directory_paths(
            effect.agents.iter().map(|id| &state.agents[id]),
            effect.worktrees.iter().map(|id| &state.worktrees[id]),
        )?,
    };
    let mut effect = effect.clone();
    effect.directory_removal = Some(directory_removal);
    let removed = finish_memory_removal(state, workspace, at)?;
    state.workspace_effects.insert(removed.id.clone(), effect);
    Ok(removed)
}

fn retained_home_identity(parent: &Sandbox) -> Result<String, SandboxStoreError> {
    parent
        .lifecycle
        .home
        .as_ref()
        .and_then(|home| home.attachment())
        .ok_or(SandboxStoreError::SandboxNotReady)?
        .identity()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

fn finish_memory_removal(
    state: &mut State,
    workspace: &Workspace,
    at: &str,
) -> Result<Workspace, SandboxStoreError> {
    finish_memory_effect(
        state,
        workspace.clone(),
        WorkspaceStatus::Removed,
        None,
        at,
        SandboxEventKind::WorkspaceRemoved {
            workspace_id: workspace.id.clone(),
        },
    )
}

fn finish_memory_effect(
    state: &mut State,
    mut workspace: Workspace,
    status: WorkspaceStatus,
    failure: Option<TypedFailure>,
    at: &str,
    event: SandboxEventKind,
) -> Result<Workspace, SandboxStoreError> {
    workspace
        .work
        .schedule(WorkspaceWorkStep::None, at.to_owned());
    workspace
        .transition(status, at.to_owned(), failure)
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    append_sandbox_event(state, &workspace.sandbox_id, at.to_owned(), event)?;
    state
        .workspaces
        .insert(workspace.id.clone(), workspace.clone());
    Ok(workspace)
}

#[cfg(test)]
mod renewal_tests {
    use super::*;
    use crate::profiles::WorkspaceProfileRef;
    use crate::sandbox::lifecycle_test_support::{sandbox, NOW};
    use crate::sandbox::store::workspace_worker::tests::workspace;
    use crate::WorkspaceProfileId;

    #[tokio::test]
    async fn workspace_renewal_expires_with_the_operation_and_fences_successors() {
        let store = InMemorySandboxStore::default();
        let mut parent = sandbox();
        parent.revision = 1;
        store.create_sandbox(parent.clone()).await.unwrap();
        let proposed = workspace(
            &parent,
            WorkspaceProfileRef {
                id: WorkspaceProfileId("wkp_renewal".into()),
                revision: 1,
            },
        );
        store.create_workspace(proposed.clone()).await.unwrap();
        let at = |offset| {
            crate::rfc3339_at(
                std::time::SystemTime::UNIX_EPOCH
                    + std::time::Duration::from_secs(
                        crate::seconds_from_rfc3339(NOW).unwrap() + offset,
                    ),
            )
        };
        let claim = |holder: &'static str, offset| {
            let store = &store;
            let id = &proposed.id;
            async move {
                store
                    .claim_workspace_work(id, holder, at(offset), at(offset + 15))
                    .await
            }
        };
        let first = claim("original", 0).await.unwrap().unwrap();
        let renew = async |claimed: &Workspace, offset| {
            store
                .renew_workspace_authority(claimed, &at(offset), &at(offset + 15))
                .await
        };
        let grant = renew(&first, 3).await.unwrap().unwrap();
        assert_eq!(grant.expires_at, at(8));
        assert_eq!(grant.valid_for, ActiveOpLease::LEASE_DURATION);
        let before = store.get_workspace(&first.id).await.unwrap().unwrap();
        assert_eq!(before.work.lease.as_ref().unwrap().expires_at, at(8));
        let first_fence = store.lock().workspace_effects[&first.id].lease.op_fence;
        assert_eq!(renew(&first, 8).await.unwrap(), None);
        assert_eq!(store.get_workspace(&first.id).await.unwrap(), Some(before));

        let reacquired = claim("original", 8).await.unwrap().unwrap();
        let second_fence = store.lock().workspace_effects[&first.id].lease.op_fence;
        assert!(second_fence > first_fence);
        assert_eq!(renew(&first, 9).await.unwrap(), None);
        assert_eq!(
            renew(&reacquired, 9).await.unwrap().unwrap().expires_at,
            at(14)
        );

        let successor = claim("successor", 14).await.unwrap().unwrap();
        let lease = store.lock().workspace_effects[&first.id].lease.clone();
        assert!(lease.op_fence > second_fence);
        assert_eq!(lease.originating_fence(), first_fence);
        assert_eq!(renew(&reacquired, 15).await.unwrap(), None);
        assert_eq!(
            store.get_workspace(&first.id).await.unwrap(),
            Some(successor.clone())
        );
        let original = store.lock().workspace_effects.remove(&first.id).unwrap();
        assert_eq!(renew(&successor, 16).await.unwrap(), None);
        assert_eq!(
            store.get_workspace(&first.id).await.unwrap(),
            Some(successor.clone())
        );
        store.lock().workspace_effects.insert(first.id, original);
        assert_eq!(
            renew(&successor, 16).await.unwrap().unwrap().expires_at,
            at(21)
        );
    }
}
