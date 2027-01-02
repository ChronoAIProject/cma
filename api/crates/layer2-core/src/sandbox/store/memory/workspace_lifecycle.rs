use super::super::workspace_worker::{WorkspaceDueKey, WorkspaceDuePage};
use super::super::{WorkspaceEffectState, WorkspaceEffectTarget};
use super::*;
use cma_operation_runner::fenced_timeout::{
    create_workspace_memory_terminal::{
        memory_create_workspace_publication, memory_workspace_expiry_fence,
        MemoryCreateWorkspaceEffect, MemoryCreateWorkspacePublication,
    },
    create_workspace_publication::WorkspacePublicationFields,
};
use crate::agent_ownership::{DuePage, ScopedCandidate, ScopedCursor, WorkScope, PROTOCOL_VERSION};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::{
    AgentStatus, SandboxReviveCause, TypedFailure, WorkspaceOrigin, WorkspaceStatus, WorktreeStatus,
};
use cma_operation_runner::fenced_timeout::remove_workspace_rules::{
    removal_pin_children, removal_pin_target,
};
use cma_operation_runner::fenced_timeout::remove_workspace_store::{
    removal_offline_result_from_store, workspace_memory_pin, RemovalOfflineObservation, WorkspaceMemoryPin,
};
use cma_operation_runner::memory_write::{
    memory_workspace_renewal, memory_workspace_renewal_expiry, MemoryWorkspaceRenewal,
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
    operation_expiry, target_authority,
};
pub(super) use removal::record_agent_delete_witness;
use removal::{
    claimed_victims_are_terminal, finish_memory_effect, finish_memory_removal, offline_parent,
    settle_claimed_offline_memory, settle_offline_memory, victims_are_terminal,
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

    // formal: blocked — Read the exact claim and both Runtime pins under the store lock, using memory_initialization_reconcile and workspace_displacement. | Shared aggregate custody and attached Home identity | No pin continues without a parent read; a pinned operation verifies the parent owner/status before the actual target observation. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::workspace_recovery_without_physical_stop_does_not_dispatch_to_a_successor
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
        use cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::{
            memory_initialization_reconcile, MemoryReconcileNext as Next,
            MemoryReconcileObservation as Observation, MemoryReconcileTargetError,
        };
        use cma_operation_runner::workspace::displacement::{
            workspace_displacement, WorkspaceDisplacement, WorkspaceRuntimePin,
        };

        let state = self.lock();
        let effect = check_memory_operation(&state, claimed, lease, workspace_clock_ms()?)?;
        let pinned = match memory_initialization_reconcile::<
            _,
            &Sandbox,
            WorkspaceEffectTarget,
            SandboxStoreError,
        >(Observation::Pin(effect.target.as_ref()))
        {
            Next::ReadParent(pinned) => pinned,
            Next::Continue => return Ok(WorkspaceDisplacement::Continue),
            _ => unreachable!("a pin observation only requests its parent or continues"),
        };
        let parent = state
            .sandboxes
            .get(&claimed.sandbox_id)
            .map(|parent| (parent.owner.as_str(), parent.status, parent));
        let (pinned, parent) = match memory_initialization_reconcile::<
            _,
            _,
            WorkspaceEffectTarget,
            SandboxStoreError,
        >(Observation::Parent {
            pin: pinned,
            owner: claimed.owner.as_str(),
            parent,
        }) {
            Next::CheckTarget { pin, parent } => (pin, parent),
            Next::Continue => return Ok(WorkspaceDisplacement::Continue),
            Next::Conflict => return Err(SandboxStoreError::Conflict),
            _ => unreachable!("a parent observation cannot return a target result"),
        };
        let observed = match WorkspaceEffectTarget::from_parent(claimed, parent) {
            Ok(target) => Ok(target),
            Err(SandboxStoreError::Conflict) => Err(MemoryReconcileTargetError::Conflict),
            Err(error) => Err(MemoryReconcileTargetError::Other(error)),
        };
        let observed = match memory_initialization_reconcile::<&WorkspaceEffectTarget, &Sandbox, _, _>(
            Observation::Target(observed),
        ) {
            Next::Compare(observed) => observed,
            Next::Error(error) => return Err(error),
            _ => unreachable!("a target observation only compares or returns its error"),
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

    // formal: blocked — Check the ordinary and numbered claim under the lock and perform the offline settlement selected by the Runner. | claimed_workspace_removal_offline_settlement
    async fn settle_offline_workspace_work(
        &self,
        claimed: &Workspace,
        at: String,
    ) -> Result<bool, SandboxStoreError> {
        let mut state = self.lock();
        check_memory_claim(&state, claimed, workspace_clock_ms()?)?;
        let observed = match settle_claimed_offline_memory(&mut state, claimed, &at) {
            Ok(workspace) => RemovalOfflineObservation::Workspace(workspace.status),
            Err(SandboxStoreError::SandboxNotReady) => RemovalOfflineObservation::ParentNotReady,
            Err(error) => RemovalOfflineObservation::Error(error),
        };
        removal_offline_result_from_store(observed)
    }

    // formal: blocked — Apply the selected rollback phase under the memory lock. | Locked aggregate lookup and clock sample | Only current executing custody at or after the deadline advances the selected phase through memory_expiry_write. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_memory_expiry_fence_updates_only_current_phase, sandbox::store::memory::workspace_lifecycle::renewal_tests::workspace_removal_first_memory_pin_requires_a_live_deadline
    async fn fence_expired_workspace_effect(
        &self,
        claimed: &Workspace,
        lease: &ActiveOpLease,
    ) -> Result<(), SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::memory_expiry_write;
        let mut state = self.lock();
        let now = workspace_clock_ms()?;
        check_memory_operation(&state, claimed, lease, now)?;
        let phase = memory_workspace_expiry_fence(lease, now).ok_or(SandboxStoreError::Conflict)?;
        let (effect, phase) =
            memory_expiry_write(Some(phase), state.workspace_effects.get_mut(&claimed.id))
                .ok_or(SandboxStoreError::Conflict)?;
        effect.lease.phase = phase;
        Ok(())
    }

    // formal: blocked — Pin under the state lock after checking current custody, runtime, and the exact terminal victims with removal_pin_target and removal_pin_children. | workspace_removal_first_memory_pin_requires_a_live_deadline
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
        let target_allowed = removal_pin_target(
            lease.phase,
            now,
            lease.deadline_at_ms,
            effect.target.as_ref().map(target_authority),
            target_authority(&target),
        );
        match workspace_memory_pin(lease.op_kind, target_allowed) {
            WorkspaceMemoryPin::Conflict => return Err(SandboxStoreError::Conflict),
            WorkspaceMemoryPin::Pin => {}
            WorkspaceMemoryPin::InspectRemovalVictims => {
                let mut entries: Vec<_> = removal_agents
                    .iter()
                    .map(|agent| (agent.id.as_str(), ()))
                    .collect();
                cma_types::content_digest::order::sort_entries(&mut entries);
                let ids: Vec<_> = entries.into_iter().map(|(id, ())| id).collect();
                let admitted: Vec<_> = effect.agents.iter().map(|id| id.as_str()).collect();
                if !removal_pin_children(
                    &admitted,
                    &ids,
                    claimed_victims_are_terminal(&state, claimed, effect),
                ) {
                    return Err(SandboxStoreError::Conflict);
                }
            }
        }
        state
            .workspace_effects
            .get_mut(&claimed.id)
            .ok_or(SandboxStoreError::Conflict)?
            .target = Some(target);
        Ok(())
    }

    // formal: blocked — Apply the admitted Ready source and commit through the locked memory aggregate and event port. | Legacy aggregate and state lock | Preserve exact admitted identity, source and normalization result through memory_ready_commit, then publish one Ready event. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_memory_publication_refuses_candidate_drift
    async fn publish_workspace_initialization(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        initialized: Workspace,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::{
            memory_ready_commit, MemoryReadyCommitError,
        };
        let mut state = self.lock();
        let now = workspace_clock_ms()?;
        authorize_memory_publication(&state, claimed, parent, lease, now)?;
        let publication = memory_create_workspace_publication::<_, _, TypedFailure>(
            memory_publication_fields(claimed),
            lease,
            now,
            MemoryCreateWorkspaceEffect::Ready {
                candidate: memory_publication_fields(&initialized),
                source: &initialized.source,
                resolved: initialized.resolved_commit.as_ref(),
            },
        );
        let MemoryCreateWorkspacePublication::Ready { source, resolved } = publication else {
            return Err(SandboxStoreError::Conflict);
        };
        let mut next = claimed.clone();
        next.source = source.clone();
        let resolved_commit = resolved.clone();
        let normalized = next.record_resolved_commit(resolved_commit);
        let resolved_commit = memory_ready_commit(normalized, next.resolved_commit.as_ref())
            .map_err(|error| match error {
                MemoryReadyCommitError::Invalid(error) => {
                    SandboxStoreError::Corrupt(error.to_string())
                }
                MemoryReadyCommitError::Missing => SandboxStoreError::Conflict,
            })?
            .clone();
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

    // formal: blocked — Apply the admitted discard and original numbered witness through memory settlement. | Legacy aggregate and state lock | The exact current creation lease binds the discarded witness and one failure event; memory_discard_write only installs the witness after successful publication. | sandbox::store::memory::workspace_lifecycle::claim_contract_tests::create_workspace_memory_discard_keeps_original_effect_on_transition_failure, sandbox::store::memory::workspace_lifecycle::renewal_tests::prepare_recovery_refuses_an_older_discard_at_the_same_timestamp
    async fn publish_workspace_initialization_discard(
        &self,
        claimed: &Workspace,
        parent: &Sandbox,
        lease: &ActiveOpLease,
        at: &str,
    ) -> Result<Workspace, SandboxStoreError> {
        use cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::memory_discard_write;
        let mut state = self.lock();
        let now = workspace_clock_ms()?;
        let settled_effect =
            authorize_memory_publication(&state, claimed, parent, lease, now)?.clone();
        let failure = TypedFailure {
            class: Workspace::INITIALIZATION_DISCARDED_CLASS.into(),
            detail: "runtime confirmed Workspace initialization was discarded".into(),
        };
        let publication = memory_create_workspace_publication::<(), (), _>(
            memory_publication_fields(claimed),
            lease,
            now,
            MemoryCreateWorkspaceEffect::Discard { failure },
        );
        let MemoryCreateWorkspacePublication::Discard {
            failure,
            operation,
            fence,
        } = publication
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let mut next = claimed.clone();
        next.settle_prepare_recovery(operation, Some(&failure));
        let published = finish_memory_effect(
            &mut state,
            next,
            WorkspaceStatus::Failed,
            Some(failure.clone()),
            at,
            SandboxEventKind::WorkspaceFailed {
                workspace_id: claimed.id.clone(),
                failure,
            },
        );
        let (workspace, mut settled_effect, operation, fence) =
            memory_discard_write(published, settled_effect, operation, fence)?;
        settled_effect.discarded_initialization = Some((operation.to_owned(), fence));
        state
            .workspace_effects
            .insert(claimed.id.clone(), settled_effect);
        Ok(workspace)
    }

    // formal: open — The locked publication authority precedes the removal gate and lazy finality read.
    // cma_operation_runner::fenced_timeout::remove_workspace_store::memory_removal_publication
    // checks the original kind and cutoff before reading admitted victims.
    // Witness: workspace_removal_first_memory_pin_requires_a_live_deadline.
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
        if !cma_operation_runner::fenced_timeout::remove_workspace_store::memory_removal_publication(
            lease.op_kind,
            lease.phase,
            now,
            lease.deadline_at_ms,
            || claimed_victims_are_terminal(&state, claimed, effect),
        ) {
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
        let now_ms = workspace_timestamp_ms(now)?;
        let renewed = match memory_workspace_renewal(
            current.operation_kind(),
            state
                .workspace_effects
                .get(&claimed.id)
                .map(|effect| &effect.lease),
            &original.holder,
            now_ms,
        ) {
            MemoryWorkspaceRenewal::Numbered(renewed) => Some(renewed),
            MemoryWorkspaceRenewal::Legacy => None,
            MemoryWorkspaceRenewal::Decline => return Ok(None),
        };
        let numbered_expiry = renewed.as_ref().map(operation_expiry).transpose()?;
        let expires_at =
            memory_workspace_renewal_expiry(lease.expires_at.clone(), until, numbered_expiry);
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

// formal: no decision — Borrow the immutable claimed Workspace coordinates used by memory publication.
fn memory_publication_fields(workspace: &Workspace) -> WorkspacePublicationFields<'_> {
    WorkspacePublicationFields {
        id: workspace.id.as_str(),
        sandbox: workspace.sandbox_id.as_str(),
        owner: workspace.owner.as_str(),
        name: &workspace.name,
        path: &workspace.path,
        revision: workspace.revision,
    }
}

fn workspace_timestamp_ms(at: &str) -> Result<i64, SandboxStoreError> {
    cma_operation_runner::fenced_timeout::create_workspace_memory_lifecycle::memory_timestamp_millis(
        crate::seconds_from_rfc3339(at),
    )
        .ok_or(SandboxStoreError::Conflict)
}

fn workspace_clock_ms() -> Result<i64, SandboxStoreError> {
    let elapsed = std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .map_err(|_| SandboxStoreError::Conflict)?;
    i64::try_from(elapsed.as_millis()).map_err(|_| SandboxStoreError::Conflict)
}
