//! In-memory Workspace custody and runtime authority checks.

use super::*;

impl InMemorySandboxStore {
    pub(super) fn claim_workspace(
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
            || !current.operation_is_due(now)
            || parent.lifecycle.checkpoint_capture.is_some()
            || (parent.defers_lifecycle_workspace(current)
                && !current.profile_bootstrap_is_ready(parent))
            || matches!(
                parent.status,
                SandboxStatus::Rotating | SandboxStatus::Reviving
            )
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
                && current.is_unclaimed_initial_prepare() =>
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
            let successor = effect
                .target
                .is_none()
                .then(|| current.restart_undispatched_removal(&effect.lease, holder, now_ms))
                .flatten();
            if let Some(lease) = successor {
                effect.originating_fence = lease.op_fence;
                effect.lease = lease;
            } else {
                effect.lease = if effect.lease.owner_member == holder {
                    effect.lease.reacquire_expired(now_ms)
                } else {
                    effect.lease.take_over(holder.into(), now_ms)
                }
                .ok_or(SandboxStoreError::Conflict)?;
            }
        } else if effect.lease.owner_member != holder {
            return Ok(None);
        }
        let expires_at = lease_expires_at.min(operation_expiry(&effect.lease)?);
        claimed
            .claim_work(holder.to_string(), now, expires_at)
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

pub(super) fn operation_expiry(lease: &ActiveOpLease) -> Result<String, SandboxStoreError> {
    let millis = u64::try_from(lease.lease_until_ms).map_err(|_| SandboxStoreError::Conflict)?;
    let until = std::time::SystemTime::UNIX_EPOCH
        .checked_add(std::time::Duration::from_millis(millis))
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(crate::rfc3339_at(until))
}

pub(super) fn workspace_effect_kind(workspace: &Workspace) -> Option<MajorOpKind> {
    match workspace.status {
        WorkspaceStatus::Preparing => Some(MajorOpKind::CreateWorkspace),
        WorkspaceStatus::Removing => Some(MajorOpKind::RemoveWorkspace),
        _ => None,
    }
}

pub(super) fn check_memory_claim<'a>(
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
    if !super::super::super::workspace_content_matches(Some(current), claimed)
        || workspace_timestamp_ms(&work.expires_at)? <= now
        || effect.lease.owner_member != work.holder
        || effect.lease.lease_until_ms <= now
        || Some(effect.lease.op_kind) != workspace_effect_kind(current)
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(effect)
}

pub(super) fn check_memory_operation<'a>(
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
        || current.originating_fence() != lease.originating_fence()
        || current.originating_fence() != effect.originating_fence
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(effect)
}

pub(super) fn memory_target(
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
        || actual.status != parent.status
        || actual.credential.key_generation != parent.credential.key_generation
        || actual.operation_lease() != parent.operation_lease()
        || WorkspaceEffectTarget::from_parent(workspace, parent)? != target
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(target)
}

pub(super) fn authorize_memory_publication<'a>(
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
