use super::*;

use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, OperationResource, QuiescenceTarget, RollbackCause,
};

impl MemoryPauseAuthority {
    pub(super) fn admitted(sandbox: &Sandbox, lease: &ActiveOpLease) -> Option<Self> {
        let runtime = sandbox.runtime.as_ref()?;
        let home = sandbox.retained_home_recovery()?;
        Some(Self {
            context: OperationContext {
                sandbox_id: sandbox.id.clone(),
                resource: OperationResource::Sandbox,
                lease: lease.clone(),
                owner_epoch: 0,
                runtime_generation: runtime.provision_generation?,
                attempt: 0,
                quiescence_target: QuiescenceTarget::RetainedRuntime {
                    runtime_id: runtime.runtime_id.clone(),
                    boot_id: runtime.boot_id.clone()?,
                    home_identity: home.home_identity.clone(),
                },
            },
            cause: None,
        })
    }

    // formal: open — Bind the stored Sandbox and runtime fields to the proved authority input.
    pub(super) fn observed_lease<'a>(&self, sandbox: &'a Sandbox) -> Option<&'a ActiveOpLease> {
        use super::super::pause_authority::{matches_pause_authority, PauseLineage, PauseTarget};

        let lease = sandbox.in_flight_operation()?;
        let original = &self.context.lease;
        let runtime = sandbox.runtime.as_ref()?;
        let home = sandbox.retained_home_recovery()?;
        let QuiescenceTarget::RetainedRuntime {
            runtime_id,
            boot_id,
            home_identity,
        } = &self.context.quiescence_target
        else {
            return None;
        };
        matches_pause_authority(
            PauseLineage {
                sandbox: self.context.sandbox_id.as_str(),
                operation: &original.op_id,
                kind: original.op_kind as u8,
                original_fence: original.originating_fence(),
                deadline_ms: original.deadline_at_ms,
            },
            PauseLineage {
                sandbox: sandbox.id.as_str(),
                operation: &lease.op_id,
                kind: lease.op_kind as u8,
                original_fence: lease.originating_fence(),
                deadline_ms: lease.deadline_at_ms,
            },
            PauseTarget {
                runtime: runtime_id,
                boot: boot_id,
                generation: self.context.runtime_generation,
                home: home_identity,
            },
            PauseTarget {
                runtime: &runtime.runtime_id,
                boot: runtime.boot_id.as_deref()?,
                generation: runtime.provision_generation?,
                home: &home.home_identity,
            },
        )
        .then_some(lease)
    }
}

impl InMemorySandboxStore {
    /// Read the original native Pause target with the current numbered write lease.
    pub fn numbered_pause_context(&self, id: &SandboxId) -> Option<OperationContext> {
        let state = self.lock();
        let row = state.sandboxes.get(id)?;
        let authority = state.pause_authority.get(id)?;
        let mut context = authority.context.clone();
        context.lease = authority.observed_lease(row)?.clone();
        Some(context)
    }

    /// Mark the current numbered Pause for rollback, or replay the first cause.
    // formal: open — Bind the locked custody and preserved lease fields to the proved marker decision.
    pub fn mark_pause_fencing_rollback(
        &self,
        context: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        use super::super::pause_marker::{pause_marker, PauseMarker};

        let mut state = self.lock();
        let state = &mut *state;
        let Some(sandbox) = state.sandboxes.get_mut(&context.sandbox_id) else {
            return Ok(Confirmed::Superseded);
        };
        if sandbox
            .operation_lease()
            .is_some_and(|lease| lease.op_fence != context.lease.op_fence)
        {
            return Ok(Confirmed::StaleFence);
        }
        let Some(authority) = state.pause_authority.get_mut(&context.sandbox_id) else {
            return Ok(Confirmed::Superseded);
        };
        let Some(lease) = authority.observed_lease(sandbox) else {
            return Ok(Confirmed::Superseded);
        };
        let mut observed = authority.context.clone();
        observed.lease = lease.clone();
        let mut expected = context.clone();
        if lease.confirms_rollback_of(&context.lease) {
            expected.lease.phase = OpExecPhase::FencingRollback;
        }
        if !observed.renews_receiver_operation(&expected) {
            return Ok(Confirmed::Superseded);
        }
        let now_ms = super::transactions::store_clock_ms()?;
        match pause_marker(
            lease.phase,
            lease.lease_until_ms,
            lease.deadline_at_ms,
            now_ms,
            authority.cause,
            cause,
        ) {
            PauseMarker::Superseded => Ok(Confirmed::Superseded),
            PauseMarker::InvalidCause => Err(SandboxStoreError::Conflict),
            PauseMarker::CorruptCause => Err(SandboxStoreError::Corrupt(
                "Pause rollback cause is missing or invalid".into(),
            )),
            PauseMarker::Replay(cause) => Ok(Confirmed::Replayed(cause)),
            PauseMarker::Install(cause) => {
                observed.lease.phase = OpExecPhase::FencingRollback;
                sandbox.lifecycle.op_lease = Some(observed.lease);
                authority.cause = Some(cause);
                Ok(Confirmed::Applied(cause))
            }
        }
    }

    /// Acquire the exact observed Pause after its current write lease expires.
    /// The admitted effect deadline stays fixed so the successor can fence
    /// rollback even when the original effect budget has elapsed.
    // formal: open — Bind the expected Sandbox row under the mutex before the existing lease transition. | lease::ActiveOpLease::reacquire_expired, lease::ActiveOpLease::take_over
    pub fn claim_expired_pause(
        &self,
        expected: &Sandbox,
        member: &str,
    ) -> Result<NumberedPauseClaim, SandboxStoreError> {
        use super::super::pause_authority::{expired_pause_claim, ExpiredPauseClaim};

        if member.is_empty() {
            return Err(SandboxStoreError::InvalidTransaction(
                "expired operation claim has invalid custody",
            ));
        }
        let expected_lease = expected
            .in_flight_operation()
            .filter(|lease| lease.op_kind == MajorOpKind::PauseSandbox)
            .ok_or(SandboxStoreError::InvalidTransaction(
                "expected an in-flight Sandbox Pause",
            ))?;
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get_mut(&expected.id) else {
            return Ok(NumberedPauseClaim::Superseded);
        };
        if current
            .operation_lease()
            .is_some_and(|lease| lease.op_fence != expected_lease.op_fence)
        {
            return Ok(NumberedPauseClaim::StaleFence);
        }
        if &*current != expected {
            return Ok(NumberedPauseClaim::Superseded);
        }

        let now_ms = super::transactions::store_clock_ms()?;
        let successor = match expired_pause_claim(
            &expected_lease.owner_member,
            member,
            expected_lease.lease_until_ms,
            now_ms,
        ) {
            ExpiredPauseClaim::Live => return Ok(NumberedPauseClaim::Superseded),
            ExpiredPauseClaim::Reacquire => expected_lease.reacquire_expired(now_ms),
            ExpiredPauseClaim::TakeOver => expected_lease.take_over(member.to_owned(), now_ms),
        }
        .ok_or(SandboxStoreError::InvalidTransaction(
            "expired operation lease cannot advance",
        ))?;
        current.lifecycle.op_lease = Some(successor.clone());
        Ok(NumberedPauseClaim::Applied(successor))
    }
}

#[async_trait]
impl SandboxAdmissionStore for InMemorySandboxStore {
    async fn sandbox_admission_replay(
        &self,
        owner: &SubjectId,
        origin: &SandboxOrigin,
    ) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
        sandbox_admission_replay(&self.lock(), owner, origin)
    }

    async fn admit_sandbox(
        &self,
        admission: SandboxAdmission,
    ) -> Result<SandboxAdmissionResult, SandboxStoreError> {
        admission.validate()?;
        let mut state = self.lock();
        let mut resource_policy = None;
        if let Some(fence) = &admission.binding {
            let binding = state
                .bindings
                .get(&fence.binding_id)
                .ok_or(SandboxStoreError::Conflict)?;
            fence.require_sandbox(binding, &admission.sandbox)?;
            resource_policy = binding.sandbox_resource_policy(&admission.sandbox)?;
        }
        let replay_key = admission.origin_key().map(|(kind, id)| {
            (
                admission.sandbox.owner.clone(),
                kind.to_owned(),
                id.to_owned(),
            )
        });
        if let Some(replay) =
            sandbox_admission_replay(&state, &admission.sandbox.owner, &admission.sandbox.origin)?
        {
            if replay.admission_fingerprint != admission.admission_fingerprint {
                return Err(SandboxStoreError::SandboxOriginConflict);
            }
            if replay.sandbox.owner != admission.sandbox.owner
                || replay.sandbox.origin != admission.sandbox.origin
            {
                return Err(SandboxStoreError::Corrupt(
                    "sandbox admission identity disagrees with its aggregate".into(),
                ));
            }
            return Ok(SandboxAdmissionResult::Existing(replay.sandbox));
        }
        super::admission::require_operator_open(&state, admission.admission_cause())?;
        let live = state
            .sandboxes
            .values()
            .filter(|sandbox| {
                sandbox.owner == admission.sandbox.owner
                    && sandbox.retired_at.is_none()
                    && !sandbox.retirement_released_owner_slot()
            })
            .count();
        let live_limit = match admission.limit_class {
            SandboxLimitClass::Owner => state
                .sandbox_quotas
                .get(&admission.sandbox.owner)
                .copied()
                .unwrap_or_default()
                .effective_limit(admission.live_limit, None),
            SandboxLimitClass::Visitor => admission.live_limit,
        };
        if live >= usize::from(live_limit) {
            let mut usage = crate::sandbox::SandboxQuotaUsage::default();
            for sandbox in state.sandboxes.values().filter(|sandbox| {
                sandbox.owner == admission.sandbox.owner && sandbox.retired_at.is_none()
            }) {
                match sandbox.status {
                    SandboxStatus::Active => usage.active += 1,
                    SandboxStatus::Retiring if sandbox.retirement_released_owner_slot() => {
                        usage.retiring_released += 1;
                    }
                    SandboxStatus::Retiring => usage.retiring_charged += 1,
                    _ => {}
                }
            }
            return Err(SandboxStoreError::LimitReached {
                limit: live_limit,
                live: u16::try_from(live).unwrap_or(u16::MAX),
                usage,
            });
        }
        let mut sandbox = admission.sandbox;
        let admission_name = admission.name;
        sandbox.name = match &admission_name {
            SandboxAdmissionName::Exact(name) => {
                if name_in_use(&state, &sandbox.owner, name) {
                    return Err(SandboxStoreError::Duplicate);
                }
                name.clone()
            }
            SandboxAdmissionName::Allocate(base) => allocated_name(&state, &sandbox.owner, base),
        };
        if sandbox.status == SandboxStatus::Provisioning && sandbox.operation_lease().is_none() {
            let kind = if sandbox.runtime.is_some() {
                crate::sandbox::lifecycle::MajorOpKind::ClaimPreparedSandbox
            } else {
                crate::sandbox::lifecycle::MajorOpKind::ProvisionSandbox
            };
            let admitted_at_ms = crate::seconds_from_rfc3339(&admission.event_at)
                .and_then(|seconds| i64::try_from(seconds).ok())
                .and_then(|seconds| seconds.checked_mul(1_000))
                .unwrap_or(1);
            let lease = crate::sandbox::lifecycle::ActiveOpLease::successor(
                None,
                format!("create:{}", sandbox.id),
                kind,
                "in-memory-admission".into(),
                admitted_at_ms,
            )
            .ok_or(SandboxStoreError::Conflict)?;
            sandbox.hydrate_operation_lease(Some(lease));
        }
        let mut candidate = state.clone();
        let id = sandbox.id.clone();
        create_record!(candidate, sandboxes, id.clone(), sandbox.clone())?;
        if let Some(policy) = resource_policy {
            candidate.resource_policies.insert(id.clone(), policy);
        }
        if let Some(key) = replay_key {
            candidate.sandbox_admissions.insert(
                key,
                (id.clone(), admission_name, admission.admission_fingerprint),
            );
        }
        append_sandbox_event(
            &mut candidate,
            &id,
            admission.event_at,
            SandboxEventKind::Created,
        )?;
        *state = candidate;
        Ok(SandboxAdmissionResult::Created(sandbox))
    }
}

#[async_trait]
impl SandboxWorkerStore for InMemorySandboxStore {
    async fn admitted_runtime_release(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<layer3_adapter::ReleasedRuntime>, SandboxStoreError> {
        Ok(self
            .lock()
            .admitted_runtime_releases
            .get(&sandbox.id)
            .cloned())
    }

    async fn runtime_loss_image(
        &self,
        sandbox: &Sandbox,
    ) -> Result<Option<String>, SandboxStoreError> {
        let state = self.lock();
        if !crate::sandbox::store::sandbox_content_matches(
            state.sandboxes.get(&sandbox.id),
            sandbox,
        ) {
            return Err(SandboxStoreError::Conflict);
        }
        let operation = sandbox
            .in_flight_operation()
            .filter(|lease| lease.op_kind == crate::sandbox::lifecycle::MajorOpKind::ReviveSandbox)
            .map(|lease| &lease.op_id);
        Ok(state
            .runtime_loss_images
            .get(&sandbox.id)
            .filter(|(key, _)| operation == Some(key))
            .map(|(_, image)| image.clone()))
    }

    async fn due_sandbox_work(
        &self,
        now: &str,
        limit: u16,
    ) -> Result<Vec<SandboxId>, SandboxStoreError> {
        if limit == 0 || limit > MAX_PAGE_SIZE {
            return Err(SandboxStoreError::InvalidPage);
        }
        let mut ids: Vec<_> = self
            .lock()
            .sandboxes
            .values()
            .filter(|sandbox| sandbox.work.is_due(now))
            .map(|sandbox| sandbox.id.clone())
            .collect();
        ids.sort_by(|left, right| left.as_str().cmp(right.as_str()));
        ids.truncate(usize::from(limit));
        Ok(ids)
    }

    async fn claim_sandbox_work(
        &self,
        id: &SandboxId,
        holder: &str,
        now: String,
        lease_expires_at: String,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get(id) else {
            return Ok(None);
        };
        if !current.work.is_due(&now)
            || current.lifecycle.checkpoint_capture.is_some()
            || current.retirement_archive_pending()
        {
            return Ok(None);
        }
        let mut claimed = current.clone();
        let expires_at = claimed.work.claim_expiry(false, &now, lease_expires_at)?;
        claimed
            .work
            .claim(holder.to_string(), &now, expires_at)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        claimed.revision = claimed
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        claimed.updated_at = now;
        claimed.validate().map_err(|error| {
            SandboxStoreError::Corrupt(format!("claimed sandbox is invalid: {error}"))
        })?;
        state.sandboxes.insert(id.clone(), claimed.clone());
        Ok(Some(claimed))
    }

    async fn renew_sandbox_authority(
        &self,
        claimed: &Sandbox,
        now: &str,
        requested_until: &str,
    ) -> Result<Option<super::super::WorkLeaseGrant>, SandboxStoreError> {
        self.renew_sandbox_work(claimed, now, requested_until)
            .await?
            .map(|until| super::super::WorkLeaseGrant::at(until, now))
            .transpose()
    }

    async fn renew_sandbox_work(
        &self,
        claimed: &Sandbox,
        now: &str,
        requested_until: &str,
    ) -> Result<Option<String>, SandboxStoreError> {
        let Some(original) = &claimed.work.lease else {
            return Err(SandboxStoreError::Conflict);
        };
        let until = super::super::work_lease::renewal_deadline(now, requested_until)?;
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get_mut(&claimed.id) else {
            return Ok(None);
        };
        fn operation_fence(
            sandbox: &Sandbox,
        ) -> Option<(
            &str,
            crate::sandbox::lifecycle::MajorOpKind,
            u64,
            crate::sandbox::lifecycle::OpExecPhase,
        )> {
            sandbox.operation_lease().map(|lease| {
                (
                    lease.op_id.as_str(),
                    lease.op_kind,
                    lease.op_fence,
                    lease.phase,
                )
            })
        }
        if current.status != claimed.status
            || current.owner != claimed.owner
            || operation_fence(current) != operation_fence(claimed)
            || current.retirement_archive_pending()
            || current.lifecycle.checkpoint_capture.is_some()
        {
            return Ok(None);
        }
        let Some(lease) = current.work.lease.as_mut().filter(|lease| {
            lease.holder == original.holder
                && lease.fence == original.fence
                && lease.expires_at.as_str() > now
        }) else {
            return Ok(None);
        };
        lease.expires_at = lease.expires_at.clone().max(until);
        Ok(Some(lease.expires_at.clone()))
    }

    async fn purge_sandbox(
        &self,
        id: &SandboxId,
        expected_revision: u64,
        now: &str,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let sandbox = state.sandboxes.get(id).ok_or(SandboxStoreError::NotFound)?;
        if sandbox.retirement_archive_pending()
            || state
                .agents
                .values()
                .any(|agent| &agent.sandbox_id == id && agent.blocks_retired_sandbox_purge())
            || sandbox.revision != expected_revision
            || sandbox.status != SandboxStatus::Retired
            || !sandbox.credential.revoke_debt.is_empty()
            || sandbox
                .purge_after
                .as_deref()
                .is_none_or(|deadline| deadline > now)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let agent_ids: Vec<_> = state
            .agents
            .values()
            .filter(|agent| &agent.sandbox_id == id)
            .map(|agent| agent.id.clone())
            .collect();
        state.sandboxes.remove(id);
        state.pause_parking.remove(id);
        state.pause_authority.remove(id);
        state.pause_rollback_results.remove(id);
        state.revive_authority.remove(id);
        state.revive_rollback_results.remove(id);
        state.runtime_loss_images.remove(id);
        state
            .sandbox_admissions
            .retain(|_, (sandbox_id, _, _)| sandbox_id != id);
        state.sandbox_events.remove(id);
        state.workspaces.retain(|_, row| &row.sandbox_id != id);
        let state = &mut *state;
        let workspaces = &state.workspaces;
        state
            .workspace_effects
            .retain(|workspace_id, _| workspaces.contains_key(workspace_id));
        state.worktrees.retain(|_, row| &row.sandbox_id != id);
        state.agents.retain(|_, row| &row.sandbox_id != id);
        state
            .agent_reuse_bindings
            .retain(|_, (agent_id, _)| !agent_ids.contains(agent_id));
        for agent_id in agent_ids {
            state.agent_logs.remove(&agent_id);
        }
        Ok(())
    }
}

fn name_in_use(state: &State, owner: &SubjectId, name: &str) -> bool {
    state.sandboxes.values().any(|sandbox| {
        &sandbox.owner == owner && sandbox.name == name && sandbox.retired_at.is_none()
    })
}

fn allocated_name(state: &State, owner: &SubjectId, base: &str) -> String {
    for number in 1_u64.. {
        let candidate = allocated_sandbox_name(base, number)
            .expect("a validated admission name can always be allocated");
        if !name_in_use(state, owner, &candidate) {
            return candidate;
        }
    }
    unreachable!("the unbounded numeric suffix space always has a free name")
}

fn sandbox_admission_replay(
    state: &State,
    owner: &SubjectId,
    origin: &SandboxOrigin,
) -> Result<Option<SandboxAdmissionReplay>, SandboxStoreError> {
    let Some((kind, id)) = origin.replay_key() else {
        return Ok(None);
    };
    let matching_ids = state
        .sandboxes
        .values()
        .filter(|sandbox| sandbox.owner == *owner && sandbox.origin == *origin)
        .map(|sandbox| &sandbox.id)
        .collect::<Vec<_>>();
    let Some((sandbox_id, name, fingerprint)) =
        state
            .sandbox_admissions
            .get(&(owner.clone(), kind.to_owned(), id.to_owned()))
    else {
        return if matching_ids.is_empty() {
            Ok(None)
        } else {
            Err(SandboxStoreError::Corrupt(
                "sandbox is missing admission replay metadata".into(),
            ))
        };
    };
    let sandbox = state.sandboxes.get(sandbox_id).ok_or_else(|| {
        SandboxStoreError::Corrupt("sandbox admission points to a missing aggregate".into())
    })?;
    if matching_ids.as_slice() != [sandbox_id]
        || sandbox.owner != *owner
        || sandbox.origin != *origin
    {
        return Err(SandboxStoreError::Corrupt(
            "sandbox admission origin disagrees with its aggregate".into(),
        ));
    }
    SandboxAdmissionReplay::from_retained(sandbox.clone(), name.clone(), fingerprint.clone())
        .map(Some)
}
