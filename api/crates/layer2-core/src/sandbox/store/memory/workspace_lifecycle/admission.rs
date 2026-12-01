//! In-memory Workspace and removal admission.

use super::*;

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
        super::super::admission::require_operator_open(&state, cause)?;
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
            let revive_lease = if sandbox.status == SandboxStatus::Paused {
                Some(
                    ActiveOpLease::successor(
                        sandbox.operation_lease(),
                        format!("{}:revision:{}", sandbox.id, sandbox.revision),
                        MajorOpKind::ReviveSandbox,
                        "in-memory".into(),
                        workspace_clock_ms()?,
                    )
                    .ok_or(SandboxStoreError::Conflict)?,
                )
            } else {
                None
            };
            let mut next_sandbox = sandbox.clone();
            let cause = match admission.kind {
                WorkspaceAdmissionKind::Trigger => SandboxReviveCause::TriggerLaunch,
                _ => SandboxReviveCause::WorkspaceCreation,
            };
            let event = next_sandbox
                .record_creation_admission(cause, admission.event_at.clone(), revive_lease)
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
        || !workspace.work.is_unclaimed_initial_prepare()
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

fn reserves_workspace_name(workspace: &Workspace) -> bool {
    workspace.removed_at.is_none()
        && !workspace.failed.as_ref().is_some_and(|failure| {
            workspace.status == WorkspaceStatus::Failed
                && failure.class == "workspace_initialize_discarded"
        })
}
