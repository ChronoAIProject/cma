use super::*;
use crate::sandbox::{lifecycle::OpExecPhase, WorkspaceStatus};
use layer3_adapter::HomeVolumeRequest;

mod due;

impl InMemorySandboxStore {
    /// Acquire the current numbered operation against the supplied store clock.
    /// A takeover retains the admitted deadline and original effect keys.
    pub fn claim_numbered_sandbox_operation(
        &self,
        id: &SandboxId,
        member: &str,
        now_ms: i64,
    ) -> Result<Option<Sandbox>, SandboxStoreError> {
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get_mut(id) else {
            return Ok(None);
        };
        if current.retirement_archive_pending() || current.lifecycle.checkpoint_capture.is_some() {
            return Ok(None);
        }
        let Some(lease) = current.in_flight_operation() else {
            return Ok(None);
        };
        let ready_at = crate::seconds_from_rfc3339(&current.work.ready_at)
            .ok_or_else(|| SandboxStoreError::Corrupt("invalid sandbox work time".into()))?;
        if i128::from(ready_at) * 1_000 > i128::from(now_ms) {
            return Ok(None);
        }
        let local = lease.owner_member == member;
        let unassigned_create = lease.owner_member == CREATE_ADMISSION_MEMBER
            && lease.op_kind == MajorOpKind::ProvisionSandbox
            && lease.op_fence == 1
            && lease.phase == OpExecPhase::Executing
            && current.revision == 1
            && current.runtime.is_none()
            && current.lifecycle.home.is_none();
        if lease.lease_until_ms > now_ms && (local || !unassigned_create) {
            return Ok(local.then(|| current.clone()));
        }
        let next = if local {
            lease.reacquire_expired(now_ms)
        } else {
            lease.take_over(member.to_owned(), now_ms)
        }
        .ok_or(SandboxStoreError::Conflict)?;
        current.hydrate_operation_lease(Some(next));
        Ok(Some(current.clone()))
    }

    /// Return a snapshot only while the exact executing claim can publish.
    pub fn read_numbered_sandbox_execution(
        &self,
        id: &SandboxId,
        lease: &ActiveOpLease,
        now_ms: i64,
    ) -> Option<Sandbox> {
        self.lock()
            .sandboxes
            .get(id)
            .filter(|current| holds_execution(current, lease, now_ms))
            .cloned()
    }

    /// Renew only the current, live execution lease without changing its fence.
    pub fn renew_numbered_sandbox_lease(
        &self,
        id: &SandboxId,
        lease: &ActiveOpLease,
        now_ms: i64,
    ) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
        let mut state = self.lock();
        let current = state.sandboxes.get_mut(id);
        let held = current.filter(|row| holds_execution(row, lease, now_ms));
        Ok(held.and_then(|row| {
            let renewed = lease.renew(now_ms)?;
            row.hydrate_operation_lease(Some(renewed.clone()));
            Some(renewed)
        }))
    }

    /// Publish progress under the exact numbered lease and aggregate revision.
    pub fn save_numbered_sandbox_progress(
        &self,
        lease: &ActiveOpLease,
        expected_revision: u64,
        proposed: Sandbox,
        now_ms: i64,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let current = state
            .sandboxes
            .get(&proposed.id)
            .ok_or(SandboxStoreError::NotFound)?;
        if !holds_execution(current, lease, now_ms)
            || proposed.in_flight_operation() != Some(lease)
            || proposed.status != current.status
            || proposed.work.attempts != current.work.attempts
        {
            return Err(SandboxStoreError::Conflict);
        }
        validate_candidate(current, &proposed)?;
        let id = proposed.id.clone();
        save_record!(state, sandboxes, id, expected_revision, proposed)
    }

    /// Record possible dispatch before leaving the exact numbered Create lease.
    pub fn record_numbered_cold_dispatch(
        &self,
        id: &SandboxId,
        lease: &ActiveOpLease,
        home: Option<&HomeVolumeRequest>,
        now_ms: i64,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let sandbox = state.sandboxes.get(id).ok_or(SandboxStoreError::NotFound)?;
        if lease.op_kind != MajorOpKind::ProvisionSandbox
            || !holds_execution(sandbox, lease, now_ms)
        {
            return Err(SandboxStoreError::Conflict);
        }
        if let Some(request) = home {
            if sandbox.lifecycle.home.as_ref().is_none_or(|stored| {
                stored.request != *request || stored.released || stored.receipt.is_some()
            }) {
                return Err(SandboxStoreError::Conflict);
            }
        }
        let dispatch = state
            .sandbox_numbered_cold_dispatch
            .entry(cold_dispatch_key(id, lease))
            .or_default();
        match home {
            Some(request) if dispatch.1.as_ref().is_none_or(|stored| stored == request) => {
                dispatch.1 = Some(request.clone());
            }
            Some(_) => return Err(SandboxStoreError::Conflict),
            None => dispatch.0 = true,
        }
        Ok(())
    }

    /// Persist Phase R1 for the exact attempt before any rollback effects.
    pub fn mark_numbered_sandbox_rollback(
        &self,
        id: &SandboxId,
        lease: &ActiveOpLease,
        attempt: u32,
        now_ms: i64,
    ) -> Result<bool, SandboxStoreError> {
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get_mut(id) else {
            return Ok(false);
        };
        if lease.phase != OpExecPhase::Executing
            || Some(lease) != current.in_flight_operation()
            || current.work.attempts != attempt
            || now_ms >= lease.lease_until_ms
        {
            return Ok(false);
        }
        let mut rollback = lease.clone();
        rollback.phase = OpExecPhase::FencingRollback;
        current.hydrate_operation_lease(Some(rollback));
        Ok(true)
    }

    /// Read dispatch evidence only for the current, live rollback authority.
    pub fn numbered_cold_dispatch_for_rollback(
        &self,
        id: &SandboxId,
        lease: &ActiveOpLease,
        now_ms: i64,
    ) -> Result<(bool, Option<HomeVolumeRequest>), SandboxStoreError> {
        let state = self.lock();
        let sandbox = state.sandboxes.get(id).ok_or(SandboxStoreError::NotFound)?;
        if lease.op_kind != MajorOpKind::ProvisionSandbox
            || lease.phase != OpExecPhase::FencingRollback
            || Some(lease) != sandbox.in_flight_operation()
            || now_ms >= lease.lease_until_ms
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(state
            .sandbox_numbered_cold_dispatch
            .get(&cold_dispatch_key(id, lease))
            .cloned()
            .unwrap_or_default())
    }

    /// Record the retry from the current executing attempt under the same lease.
    pub fn schedule_numbered_sandbox_retry(
        &self,
        id: &SandboxId,
        lease: &ActiveOpLease,
        attempt: u32,
        now_ms: i64,
        ready_at_ms: i64,
    ) -> Result<bool, SandboxStoreError> {
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get_mut(id) else {
            return Ok(false);
        };
        if !holds_execution(current, lease, now_ms)
            || current.work.attempts != attempt
            || ready_at_ms < now_ms
            || ready_at_ms > lease.deadline_at_ms
        {
            return Ok(false);
        }
        let milliseconds = u64::try_from(ready_at_ms).map_err(|_| SandboxStoreError::Conflict)?;
        let ready_at = std::time::SystemTime::UNIX_EPOCH
            .checked_add(std::time::Duration::from_millis(milliseconds))
            .ok_or(SandboxStoreError::Conflict)?;
        current.work.attempts = attempt.checked_add(1).ok_or(SandboxStoreError::Conflict)?;
        current.work.ready_at = crate::rfc3339_at(ready_at);
        Ok(true)
    }

    /// Publish the exact current operation's terminal aggregate and status event together.
    pub fn publish_numbered_sandbox_success(
        &self,
        claimed: &Sandbox,
        proposed: Sandbox,
        workspaces: Vec<Workspace>,
        now_ms: i64,
    ) -> Result<(), SandboxStoreError> {
        let mut state = self.lock();
        let current = state
            .sandboxes
            .get(&claimed.id)
            .ok_or(SandboxStoreError::NotFound)?;
        let current_lease = current
            .in_flight_operation()
            .ok_or(SandboxStoreError::Conflict)?;
        if !holds_execution(current, current_lease, now_ms)
            || Some(current_lease) != claimed.in_flight_operation()
            || current.revision != claimed.revision
            || current.work.attempts != claimed.work.attempts
            || proposed.status == current.status
            || current.status.transition(proposed.status).is_err()
            || proposed.in_flight_operation().is_some()
            || proposed.operation_lease() != Some(current_lease)
        {
            return Err(SandboxStoreError::Conflict);
        }
        validate_candidate(current, &proposed)?;
        let event = SandboxEventKind::StatusChanged {
            from: current.status,
            to: proposed.status,
        };
        let at = proposed.updated_at.clone();
        let id = proposed.id.clone();
        let dispatch = cold_dispatch_key(&id, current_lease);
        let mut candidate = state.clone();
        for workspace in workspaces {
            if !matches!(
                current_lease.op_kind,
                MajorOpKind::ProvisionSandbox | MajorOpKind::ClaimPreparedSandbox
            ) || workspace.validate_prerequisites(&proposed).is_err()
                || candidate.workspaces.values().any(|stored| {
                    stored.sandbox_id == id
                        && stored.name == workspace.name
                        && stored.removed_at.is_none()
                })
            {
                return Err(SandboxStoreError::Conflict);
            }
            let workspace_id = workspace.id.clone();
            let ready = match workspace.status {
                WorkspaceStatus::Ready if workspace.work_is_settled() => Some(
                    workspace
                        .resolved_commit
                        .clone()
                        .ok_or(SandboxStoreError::Conflict)?,
                ),
                WorkspaceStatus::Preparing
                    if workspace.operation_lease().is_some_and(|lease| {
                        lease.op_kind == MajorOpKind::CreateWorkspace
                            && lease.phase == OpExecPhase::Executing
                    }) =>
                {
                    None
                }
                _ => return Err(SandboxStoreError::Conflict),
            };
            create_record!(candidate, workspaces, workspace_id.clone(), workspace)?;
            append_sandbox_event(
                &mut candidate,
                &id,
                at.clone(),
                SandboxEventKind::WorkspaceCreated {
                    workspace_id: workspace_id.clone(),
                },
            )?;
            if let Some(resolved_commit) = ready {
                append_sandbox_event(
                    &mut candidate,
                    &id,
                    at.clone(),
                    SandboxEventKind::WorkspaceReady {
                        workspace_id,
                        resolved_commit,
                    },
                )?;
            }
        }
        save_record!(candidate, sandboxes, id.clone(), claimed.revision, proposed)?;
        append_sandbox_event(&mut candidate, &id, at, event)?;
        candidate.sandbox_numbered_cold_dispatch.remove(&dispatch);
        *state = candidate;
        Ok(())
    }

    /// Publish an R3 failure only if R1 closed dispatch before any effect could start.
    pub fn publish_undispatched_numbered_create_failure(
        &self,
        id: &SandboxId,
        lease: &ActiveOpLease,
        now_ms: i64,
        at: String,
        failure: crate::sandbox::TypedFailure,
    ) -> Result<bool, SandboxStoreError> {
        let mut state = self.lock();
        let Some(current) = state.sandboxes.get(id) else {
            return Ok(false);
        };
        let key = cold_dispatch_key(id, lease);
        if lease.op_kind != MajorOpKind::ProvisionSandbox
            || lease.phase != OpExecPhase::FencingRollback
            || Some(lease) != current.in_flight_operation()
            || now_ms >= lease.lease_until_ms
            || current.runtime.is_some()
            || current.lifecycle.home.is_some()
            || state.sandbox_numbered_cold_dispatch.contains_key(&key)
        {
            return Ok(false);
        }
        let mut failed = current.clone();
        failed
            .transition(SandboxStatus::Failed, at.clone(), Some(failure))
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        failed.work.settle(at.clone());
        validate_candidate(current, &failed)?;
        let mut candidate = state.clone();
        save_record!(candidate, sandboxes, id.clone(), current.revision, failed)?;
        append_sandbox_event(
            &mut candidate,
            id,
            at,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Provisioning,
                to: SandboxStatus::Failed,
            },
        )?;
        *state = candidate;
        Ok(true)
    }
}

fn cold_dispatch_key(id: &SandboxId, lease: &ActiveOpLease) -> (SandboxId, String, u64) {
    (id.clone(), lease.op_id.clone(), lease.originating_fence())
}

fn holds_execution(current: &Sandbox, lease: &ActiveOpLease, now_ms: i64) -> bool {
    lease.phase == OpExecPhase::Executing
        && Some(lease) == current.in_flight_operation()
        && now_ms < lease.lease_until_ms.min(lease.deadline_at_ms)
}

fn validate_candidate(current: &Sandbox, next: &Sandbox) -> Result<(), SandboxStoreError> {
    if next.id != current.id
        || next.owner != current.owner
        || next.origin != current.origin
        || next.profile != current.profile
        || next.lifecycle.custom_runtime != current.lifecycle.custom_runtime
    {
        return Err(SandboxStoreError::Conflict);
    }
    current
        .validate_runtime_generation_successor(next)
        .and_then(|()| current.validate_service_access_successor(next))
        .and_then(|()| current.validate_unpublished_recovery_save(next))
        .and_then(|()| current.validate_checkpoint_capture_successor(next))
        .and_then(|()| current.validate_retirement_archive_successor(next))
        .map_err(|_| SandboxStoreError::Conflict)?;
    next.validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle_test_support::{sandbox, NOW};

    #[tokio::test]
    async fn numbered_takeover_fences_terminal_publication_at_the_current_revision() {
        let store = InMemorySandboxStore::default();
        let now = i64::try_from(crate::seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1_000;
        let mut provisioning = sandbox();
        let active = provisioning.clone();
        provisioning.revision = 1;
        provisioning.status = SandboxStatus::Provisioning;
        provisioning.credential.current = None;
        provisioning.credential.delivered = false;
        provisioning.credential.key_generation = 0;
        provisioning.runtime = None;
        let lease = ActiveOpLease::successor(
            None,
            "fixture-operation".into(),
            MajorOpKind::ProvisionSandbox,
            "first".into(),
            now,
        )
        .unwrap();
        provisioning.hydrate_operation_lease(Some(lease.clone()));
        store.create_sandbox(provisioning.clone()).await.unwrap();
        assert_eq!(
            store
                .claim_numbered_sandbox_operation(&provisioning.id, "first", now)
                .unwrap(),
            Some(provisioning.clone())
        );
        assert!(store
            .claim_numbered_sandbox_operation(
                &provisioning.id,
                "successor",
                lease.lease_until_ms - 1
            )
            .unwrap()
            .is_none());
        let successor = store
            .claim_numbered_sandbox_operation(&provisioning.id, "successor", lease.lease_until_ms)
            .unwrap()
            .unwrap();
        let successor_lease = successor.in_flight_operation().unwrap();
        assert_eq!(
            store.record_numbered_cold_dispatch(
                &provisioning.id,
                &lease,
                None,
                lease.lease_until_ms
            ),
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(successor_lease.op_fence, lease.op_fence + 1);
        assert_eq!(successor_lease.op_id, lease.op_id);
        assert_eq!(
            successor_lease.originating_fence(),
            lease.originating_fence()
        );
        assert_eq!(successor_lease.deadline_at_ms, lease.deadline_at_ms);
        assert_eq!(successor.revision, provisioning.revision);
        let mut proposed = active;
        proposed.revision = successor.revision + 1;
        proposed.updated_at = NOW.into();
        proposed.hydrate_operation_lease(Some(successor_lease.clone()));
        proposed.validate().unwrap();
        let events_before = store.sandbox_events(&provisioning.id, 0, 10).await.unwrap();
        assert_eq!(
            store.publish_numbered_sandbox_success(
                &provisioning,
                proposed.clone(),
                Vec::new(),
                lease.lease_until_ms
            ),
            Err(SandboxStoreError::Conflict)
        );
        assert_eq!(
            store.get_sandbox(&provisioning.id).await.unwrap(),
            Some(successor.clone())
        );
        assert_eq!(
            store.sandbox_events(&provisioning.id, 0, 10).await.unwrap(),
            events_before
        );
        store
            .publish_numbered_sandbox_success(
                &successor,
                proposed.clone(),
                Vec::new(),
                lease.lease_until_ms,
            )
            .unwrap();
        assert_eq!(
            store.get_sandbox(&provisioning.id).await.unwrap(),
            Some(proposed)
        );
        let events = store.sandbox_events(&provisioning.id, 0, 10).await.unwrap();
        assert_eq!(events.len(), events_before.len() + 1);
        assert_eq!(
            events.last().unwrap().kind,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Provisioning,
                to: SandboxStatus::Active,
            }
        );
    }
}
