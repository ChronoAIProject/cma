use super::super::workspace_worker::{WorkspaceDueKey, WorkspaceDuePage};
use super::super::{WorkspaceEffectState, WorkspaceEffectTarget};
use super::*;
use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope, PROTOCOL_VERSION};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{
    AgentStatus, SandboxReviveCause, TypedFailure, WorkspaceOrigin, WorkspaceStatus, WorktreeStatus,
};

mod admission;
#[cfg(test)]
mod claim_contract_tests;
mod claims;
mod removal;
#[cfg(test)]
mod renewal_tests;

use claims::{
    authorize_memory_publication, check_memory_claim, check_memory_operation, memory_target,
    operation_expiry,
};
pub(super) use removal::record_agent_delete_witness;
use removal::{
    finish_memory_effect, finish_memory_removal, offline_parent, settle_offline_memory,
    victims_are_terminal,
};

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

    // formal: blocked — Read the exact claim and both Runtime pins under the store lock. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::workspace_recovery_without_physical_stop_does_not_dispatch_to_a_successor
    async fn reconcile_workspace_initialization(
        &self,
        claimed: &Workspace,
        lease: &ActiveOpLease,
        _at: &str,
        _adapter: &dyn layer3_adapter::SandboxAdapter,
        _deployment: &str,
    ) -> Result<
        cma_operation_runner::workspace::displacement::WorkspaceDisplacement,
        SandboxStoreError,
    > {
        use cma_operation_runner::workspace::displacement::{
            workspace_displacement, WorkspaceDisplacement, WorkspaceRuntimePin,
        };

        let state = self.lock();
        let effect = check_memory_operation(&state, claimed, lease, workspace_clock_ms()?)?;
        let Some(pinned) = &effect.target else {
            return Ok(WorkspaceDisplacement::Continue);
        };
        let parent = state
            .sandboxes
            .get(&claimed.sandbox_id)
            .ok_or(SandboxStoreError::Conflict)?;
        if parent.owner != claimed.owner {
            return Err(SandboxStoreError::Conflict);
        }
        if matches!(
            parent.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        ) {
            return Ok(WorkspaceDisplacement::Continue);
        }
        let observed = match WorkspaceEffectTarget::from_parent(claimed, parent) {
            Ok(target) => Some(target),
            Err(SandboxStoreError::Conflict) => None,
            Err(error) => return Err(error),
        };
        Ok(workspace_displacement(
            Some(WorkspaceRuntimePin {
                sandbox_id: claimed.sandbox_id.as_str(),
                runtime_id: &pinned.runtime,
                generation: pinned.generation,
                boot_id: &pinned.boot,
                home_identity: &pinned.home,
            }),
            observed.as_ref().map(|target| WorkspaceRuntimePin {
                sandbox_id: parent.id.as_str(),
                runtime_id: &target.runtime,
                generation: target.generation,
                boot_id: &target.boot,
                home_identity: &target.home,
            }),
            None,
        ))
    }

    async fn advance_workspace_removal_children(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<Option<Vec<Agent>>, SandboxStoreError> {
        removal::advance_active_removal(&mut self.lock(), claimed, parent, lease, at)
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
        next.settle_prepare_recovery(&lease.op_id, None);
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
        let mut settled_effect =
            authorize_memory_publication(&state, claimed, parent, lease, workspace_clock_ms()?)?
                .clone();
        if lease.op_kind != MajorOpKind::CreateWorkspace {
            return Err(SandboxStoreError::Conflict);
        }
        let failure = TypedFailure {
            class: Workspace::INITIALIZATION_DISCARDED_CLASS.into(),
            detail: "runtime confirmed Workspace initialization was discarded".into(),
        };
        let mut next = claimed.clone();
        next.settle_prepare_recovery(&lease.op_id, Some(&failure));
        let workspace = finish_memory_effect(
            &mut state,
            next,
            WorkspaceStatus::Failed,
            Some(failure.clone()),
            at,
            SandboxEventKind::WorkspaceFailed {
                workspace_id: claimed.id.clone(),
                failure,
            },
        )?;
        settled_effect.discarded_initialization = Some((lease.op_id.clone(), lease.op_fence));
        state
            .workspace_effects
            .insert(claimed.id.clone(), settled_effect);
        Ok(workspace)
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
                workspace.operation_is_due(now)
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
            .filter(|workspace| workspace.operation_is_due(now))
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
                workspace.operation_is_due(now)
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
        if current.status != claimed.status
            || current.resolved_commit != claimed.resolved_commit
            || current.work.prepare_recovery != claimed.work.prepare_recovery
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
            current.operation_kind(),
            state.workspace_effects.get(&claimed.id),
        ) {
            (Some(kind), Some(effect))
                if effect.lease.op_kind == kind && effect.lease.owner_member == original.holder =>
            {
                let Some(renewed) = effect.lease.renew(now_ms) else {
                    return Ok(None);
                };
                expires_at = expires_at.min(operation_expiry(&renewed)?);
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
