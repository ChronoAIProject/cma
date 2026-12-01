use super::*;
use crate::sandbox::{lifecycle::OpExecPhase, WorkspaceStatus};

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
        if lease.lease_until_ms > now_ms {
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
        {
            return Err(SandboxStoreError::Conflict);
        }
        validate_candidate(current, &proposed)?;
        let id = proposed.id.clone();
        save_record!(state, sandboxes, id, expected_revision, proposed)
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
        *state = candidate;
        Ok(())
    }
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
