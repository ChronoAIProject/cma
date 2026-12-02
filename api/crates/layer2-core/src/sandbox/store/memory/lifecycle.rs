use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

mod numbered;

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
        if live >= usize::from(admission.live_limit) {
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
                limit: admission.live_limit,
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
        if sandbox.runtime.is_none() && sandbox.operation_lease().is_none() {
            let admitted_at_ms = crate::seconds_from_rfc3339(&admission.event_at)
                .and_then(|seconds| i64::try_from(seconds).ok())
                .and_then(|seconds| seconds.checked_mul(1_000))
                .ok_or(SandboxStoreError::InvalidTransaction(
                    "invalid sandbox admission clock",
                ))?;
            let lease = ActiveOpLease::successor(
                None,
                format!("create:{}", sandbox.id),
                MajorOpKind::ProvisionSandbox,
                "in-memory".into(),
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
            .filter(|sandbox| work_due(sandbox, now))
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
        if !work_due(current, &now) {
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

fn work_due(sandbox: &Sandbox, now: &str) -> bool {
    (sandbox.in_flight_operation().is_some() || retired_purge_due(sandbox, now))
        && sandbox.work.is_due(now)
        && sandbox.lifecycle.checkpoint_capture.is_none()
        && !sandbox.retirement_archive_pending()
}

fn retired_purge_due(sandbox: &Sandbox, now: &str) -> bool {
    use crate::sandbox::lifecycle::MajorOpKind;

    sandbox.status == SandboxStatus::Retired
        && sandbox
            .operation_lease()
            .is_some_and(|lease| lease.op_kind == MajorOpKind::RetireSandbox)
        && sandbox
            .purge_after
            .as_deref()
            .and_then(crate::seconds_from_rfc3339)
            .zip(crate::seconds_from_rfc3339(now))
            .is_some_and(|(deadline, now)| deadline <= now)
}

#[tokio::test]
async fn archive_only_runtime_loss_cannot_be_discovered_or_claimed() {
    use crate::sandbox::lifecycle_test_support::{checkpoint, sandbox, IDLE_AT, NOW};

    let mut failed = sandbox();
    failed.lifecycle.checkpoints.latest = Some(checkpoint(1, IDLE_AT));
    failed.recover_runtime_loss(&[], false, NOW.into()).unwrap();
    assert_eq!(failed.status, SandboxStatus::Failed);
    assert!(failed.work.is_due(NOW));
    assert!(failed.in_flight_operation().is_none());
    failed.validate().unwrap();
    let store = InMemorySandboxStore::default();
    store
        .lock()
        .sandboxes
        .insert(failed.id.clone(), failed.clone());
    assert!(store.due_sandbox_work(NOW, 10).await.unwrap().is_empty());
    assert!(store
        .claim_sandbox_work(
            &failed.id,
            "worker",
            NOW.into(),
            "2026-09-05T00:35:00Z".into(),
        )
        .await
        .unwrap()
        .is_none());
    assert_eq!(store.get_sandbox(&failed.id).await.unwrap(), Some(failed));
}

#[tokio::test]
async fn catalogue_admission_persists_the_initial_sandbox_operation() {
    use crate::sandbox::lifecycle::OpExecPhase;
    use crate::sandbox::lifecycle_test_support::{sandbox, NOW};

    let store = InMemorySandboxStore::default();
    let mut fresh = sandbox();
    fresh.profile.digest = crate::profiles::content_digest(&fresh.profile.content).unwrap();
    fresh.status = SandboxStatus::Provisioning;
    fresh.runtime = None;
    fresh.credential.key_generation = 0;
    fresh.credential.delivered = false;
    fresh.credential.current = None;
    fresh.revision = 1;
    fresh.origin = SandboxOrigin::Trigger {
        launch_id: "catalogue-admission".into(),
    };
    let name = SandboxAdmissionName::Exact(fresh.name.clone());
    let admission = SandboxAdmission::new(fresh, name, 1, NOW.into()).unwrap();
    let SandboxAdmissionResult::Created(created) = store
        .admit_catalogue_sandbox(admission.clone())
        .await
        .unwrap()
    else {
        panic!("expected the first admission to create a Sandbox");
    };
    let lease = created.in_flight_operation().unwrap();
    let admitted_at_ms = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
    assert_eq!(lease.op_id, format!("create:{}", created.id));
    assert_eq!(lease.op_kind, MajorOpKind::ProvisionSandbox);
    assert_eq!(lease.phase, OpExecPhase::Executing);
    assert_eq!(lease.op_fence, 1);
    assert_eq!(lease.originating_fence(), 1);
    assert_eq!(lease.lease_until_ms, admitted_at_ms + 5_000);
    assert_eq!(lease.deadline_at_ms, admitted_at_ms + 120_000);
    assert_eq!(
        store.admit_catalogue_sandbox(admission).await.unwrap(),
        SandboxAdmissionResult::Existing(created.clone()),
    );
    assert_eq!(
        store.due_sandbox_work(NOW, 10).await.unwrap(),
        [created.id.clone()],
    );
    let events = store.sandbox_events(&created.id, 0, 10).await.unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].kind, SandboxEventKind::Created);
    assert_eq!(store.get_sandbox(&created.id).await.unwrap(), Some(created));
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
