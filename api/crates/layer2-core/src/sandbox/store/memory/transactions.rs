//! Atomic in-memory aggregate/event commits share the persisted store guards.
use std::time::{SystemTime, UNIX_EPOCH};

use super::super::lifecycle_command::memory_lifecycle_lease_at;
use super::*;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};

pub(super) mod pause_parking;
pub(super) mod revive_admission;

#[async_trait]
impl SandboxTransactionStore for InMemorySandboxStore {
    async fn admit_operator_retirement(
        &self,
        sandbox: &Sandbox,
        requested_at: &str,
    ) -> Result<Sandbox, SandboxStoreError> {
        crate::seconds_from_rfc3339(requested_at).ok_or(SandboxStoreError::InvalidTransaction(
            "invalid retirement timestamp",
        ))?;
        let mut state = self.lock();
        let current = state
            .sandboxes
            .get(&sandbox.id)
            .ok_or(SandboxStoreError::NotFound)?;
        if current != sandbox || current.lifecycle.runtime_provision.is_some() {
            return Err(SandboxStoreError::Conflict);
        }
        let lease = ActiveOpLease::successor(
            current.operation_lease(),
            operator_retirement_operation_id(current),
            MajorOpKind::RetireSandbox,
            "in-memory-operator-retirement".into(),
            store_clock_ms()?,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        let mut next = current.clone();
        next.begin_retirement(requested_at.to_owned(), lease)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let mut candidate = state.clone();
        candidate.sandboxes.insert(next.id.clone(), next.clone());
        append_sandbox_event(
            &mut candidate,
            &next.id,
            requested_at.to_owned(),
            SandboxEventKind::StatusChanged {
                from: sandbox.status,
                to: next.status,
            },
        )?;
        *state = candidate;
        Ok(next)
    }

    async fn commit_sandbox_lifecycle_command(
        &self,
        current: &Sandbox,
        command: &SandboxLifecycleCommand,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError> {
        if current.id != command.sandbox_id || current.owner != command.owner {
            return Err(SandboxStoreError::NotFound);
        }
        let mut state = self.lock();
        require_current(&state, current)?;
        let kind = match (&command.kind, current.status) {
            (SandboxLifecycleCommandKind::Pause { .. }, SandboxStatus::Active) => {
                Some(MajorOpKind::PauseSandbox)
            }
            (SandboxLifecycleCommandKind::Revive { .. }, SandboxStatus::Paused) => {
                Some(MajorOpKind::ReviveSandbox)
            }
            _ => None,
        };
        let lease = kind
            .map(|kind| memory_lifecycle_lease_at(current, kind, store_clock_ms()?))
            .transpose()?;
        let application = apply_sandbox_lifecycle_command(current.clone(), command, lease)?;
        let SandboxLifecycleCommandApplication::Commit {
            expected_revision,
            sandbox,
            event,
        } = application
        else {
            return Ok(application.result());
        };
        self.apply_transaction(
            &mut state,
            SandboxTransaction::SaveSandboxAndAppend {
                command_revival: None,
                released_runtime: None,
                expected_revision,
                sandbox: Box::new(sandbox.clone()),
                event_at: command.requested_at.clone(),
                event,
            },
        )?;
        let sandbox = state
            .sandboxes
            .get(&current.id)
            .ok_or(SandboxStoreError::NotFound)?
            .clone();
        Ok(SandboxLifecycleCommandResult::Accepted(
            SandboxLifecycleCommandOutcome {
                sandbox,
                disposition: SandboxLifecycleCommandDisposition::Scheduled,
            },
        ))
    }

    async fn launch_grant_repair_lease(
        &self,
        current: &Sandbox,
        _launch_id: &str,
        _requested_at: &str,
    ) -> Result<ActiveOpLease, SandboxStoreError> {
        let state = self.lock();
        require_current(&state, current)?;
        memory_lifecycle_lease_at(current, MajorOpKind::ProvisionSandbox, store_clock_ms()?)
    }

    async fn retire_owned_sandbox(
        &self,
        sandbox: &Sandbox,
        requested_at: &str,
    ) -> Result<Sandbox, SandboxStoreError> {
        let now_ms = crate::seconds_from_rfc3339(requested_at)
            .and_then(|seconds| i64::try_from(seconds).ok())
            .and_then(|seconds| seconds.checked_mul(1_000))
            .ok_or(SandboxStoreError::InvalidTransaction(
                "invalid retirement timestamp",
            ))?;
        let mut state = self.lock();
        let current = state
            .sandboxes
            .get(&sandbox.id)
            .ok_or(SandboxStoreError::NotFound)?;
        if current.owner != sandbox.owner {
            return Err(SandboxStoreError::NotFound);
        }
        if matches!(
            current.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        ) {
            return Ok(current.clone());
        }
        if current != sandbox {
            return Err(SandboxStoreError::Conflict);
        }
        let op_id = crate::DeterministicKeyTree::ingress_scope_key(
            current.owner.as_str(),
            "retire_sandbox",
            current.id.as_str(),
        );
        let lease = ActiveOpLease::successor(
            current.operation_lease(),
            op_id,
            MajorOpKind::RetireSandbox,
            "in-memory-owner-retirement".into(),
            now_ms,
        )
        .ok_or(SandboxStoreError::Conflict)?;
        let mut next = current.clone();
        next.begin_retirement(requested_at.to_owned(), lease)
            .map_err(|_| SandboxStoreError::Conflict)?;
        next.hydrate_owner_slot_released(true);
        current
            .validate_retirement_archive_successor(&next)
            .map_err(|_| SandboxStoreError::Conflict)?;
        let mut candidate = state.clone();
        candidate.sandboxes.insert(next.id.clone(), next.clone());
        append_sandbox_event(
            &mut candidate,
            &next.id,
            requested_at.to_owned(),
            SandboxEventKind::StatusChanged {
                from: sandbox.status,
                to: next.status,
            },
        )?;
        *state = candidate;
        Ok(next)
    }

    async fn commit(&self, transaction: SandboxTransaction) -> Result<(), SandboxStoreError> {
        self.apply_transaction(&mut self.lock(), transaction)
    }

    async fn commit_command_revival(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<Sandbox, SandboxStoreError> {
        let SandboxTransaction::SaveSandboxAndAppend {
            command_revival: Some(_),
            sandbox,
            ..
        } = &transaction
        else {
            return Err(SandboxStoreError::InvalidTransaction(
                "expected an authorized command revival",
            ));
        };
        let id = sandbox.id.clone();
        let mut state = self.lock();
        self.apply_transaction(&mut state, transaction)?;
        state
            .sandboxes
            .get(&id)
            .cloned()
            .ok_or(SandboxStoreError::NotFound)
    }
}

impl InMemorySandboxStore {
    fn apply_transaction(
        &self,
        state: &mut State,
        transaction: SandboxTransaction,
    ) -> Result<(), SandboxStoreError> {
        let mut candidate = state.clone();
        match transaction {
            SandboxTransaction::CreateWorktreeAndAgent {
                worktree,
                agent,
                event_at,
                event,
            } => {
                if agent.worktree_id != worktree.id || agent.sandbox_id != worktree.sandbox_id {
                    return Err(SandboxStoreError::InvalidTransaction("lineage mismatch"));
                }
                let sandbox_id = worktree.sandbox_id.clone();
                let worktree_id = worktree.id.clone();
                let agent_id = agent.id.clone();
                create_record!(candidate, worktrees, worktree_id, *worktree)?;
                create_record!(candidate, agents, agent_id, *agent)?;
                append_sandbox_event(&mut candidate, &sandbox_id, event_at, event)?;
            }
            SandboxTransaction::SaveSandboxAndAppend {
                command_revival,
                released_runtime: _,
                expected_revision,
                sandbox,
                event_at,
                event,
            } => {
                let trigger = command_revival
                    .as_ref()
                    .map(|proof| {
                        command_revival::validate(
                            &mut candidate,
                            proof,
                            &sandbox,
                            &event_at,
                            &event,
                        )
                    })
                    .transpose()?;
                let id = sandbox.id.clone();
                if candidate.sandboxes.get(&id).is_some_and(|current| {
                    current.owner != sandbox.owner
                        || current
                            .validate_retirement_archive_successor(&sandbox)
                            .is_err()
                        || current
                            .validate_unpublished_recovery_save(&sandbox)
                            .is_err()
                        || current
                            .validate_service_access_transaction(&sandbox, &event, &event_at)
                            .is_err()
                        || crate::sandbox::ProvisioningExecution::validate_successor(
                            current.work.execution,
                            sandbox.work.execution,
                        )
                        .is_err()
                        || current
                            .validate_checkpoint_capture_successor(&sandbox)
                            .is_err()
                        || current.origin != sandbox.origin
                        || current
                            .validate_runtime_generation_successor(&sandbox)
                            .is_err()
                }) {
                    return Err(SandboxStoreError::Conflict);
                }
                save_record!(
                    candidate,
                    sandboxes,
                    id.clone(),
                    expected_revision,
                    *sandbox
                )?;
                let previous = state
                    .sandboxes
                    .get(&id)
                    .ok_or(SandboxStoreError::NotFound)?;
                pause_parking::record_cancellation(&mut candidate, previous, &event)?;
                append_sandbox_event(&mut candidate, &id, event_at.clone(), event)?;
                pause_parking::stage_admission(&mut candidate, previous, &event_at)?;
                revive_admission::stage_admission(&mut candidate, previous, trigger)?;
                if let Some(proof) = command_revival {
                    proof
                        .require_current()
                        .map_err(|_| SandboxStoreError::Conflict)?;
                }
            }
            SandboxTransaction::SaveWorkspaceAndAppend {
                expected_revision,
                workspace,
                event_at,
                event,
                ..
            } => {
                let id = workspace.id.clone();
                let sandbox_id = workspace.sandbox_id.clone();
                if candidate.workspaces.get(&id).is_some_and(|current| {
                    crate::sandbox::ProvisioningExecution::validate_successor(
                        current.work.execution,
                        workspace.work.execution,
                    )
                    .is_err()
                }) {
                    return Err(SandboxStoreError::Conflict);
                }
                save_record!(candidate, workspaces, id, expected_revision, *workspace)?;
                append_sandbox_event(&mut candidate, &sandbox_id, event_at, event)?;
            }
        }
        *state = candidate;
        Ok(())
    }
}

fn require_current(state: &State, expected: &Sandbox) -> Result<(), SandboxStoreError> {
    match state.sandboxes.get(&expected.id) {
        Some(current) if current == expected => Ok(()),
        Some(_) => Err(SandboxStoreError::Conflict),
        None => Err(SandboxStoreError::NotFound),
    }
}

pub(super) fn store_clock_ms() -> Result<i64, SandboxStoreError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .ok_or_else(|| SandboxStoreError::Unavailable("invalid in-memory store clock".into()))
}

#[cfg(test)]
#[tokio::test]
async fn delayed_operator_retirement_uses_store_clock_and_keeps_event_time() {
    use crate::sandbox::lifecycle::MajorOpKind;
    use std::time::{SystemTime, UNIX_EPOCH};

    let store = InMemorySandboxStore::default();
    let parent = crate::sandbox::retained_reopen_tests::fixture()
        .snapshot
        .retained
        .sandbox;
    store
        .lock()
        .sandboxes
        .insert(parent.id.clone(), parent.clone());
    let requested_at = "2026-01-01T00:00:00Z";
    let before_ms = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let retired = store
        .admit_operator_retirement(&parent, requested_at)
        .await
        .unwrap();
    let lease = retired.in_flight_operation().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    assert!(lease.lease_until_ms >= before_ms + 5_000);
    assert!(lease.deadline_at_ms >= before_ms + 30_000);
    assert_eq!(retired.updated_at, requested_at);
    let state = store.lock();
    assert_eq!(
        state.sandbox_events[&parent.id][0].appended_at,
        requested_at
    );
}

#[cfg(test)]
#[tokio::test]
async fn operator_retirement_preempts_clean_create_and_keeps_reserved_create() {
    use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use crate::sandbox::SandboxRuntimeProvisionReservation;

    let store = InMemorySandboxStore::default();
    let mut parent = crate::sandbox::retained_reopen_tests::fixture()
        .snapshot
        .retained
        .sandbox;
    parent.status = SandboxStatus::Provisioning;
    parent.failure = None;
    parent.runtime = None;
    let previous = ActiveOpLease::successor(
        None,
        "fixture-create".into(),
        MajorOpKind::ProvisionSandbox,
        "fixture".into(),
        10_000,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(previous));
    let mut reserved = parent.clone();
    reserved.lifecycle.runtime_provision = Some(SandboxRuntimeProvisionReservation {
        operation_id: "fixture-create".into(),
        generation: 1,
    });
    store
        .lock()
        .sandboxes
        .insert(parent.id.clone(), reserved.clone());
    let requested_at = "2026-01-01T00:00:00Z";
    assert!(matches!(
        store
            .admit_operator_retirement(&reserved, requested_at)
            .await,
        Err(SandboxStoreError::Conflict)
    ));
    {
        let mut state = store.lock();
        assert_eq!(state.sandboxes.get(&parent.id), Some(&reserved));
        assert!(!state.sandbox_events.contains_key(&parent.id));
        state.sandboxes.insert(parent.id.clone(), parent.clone());
    }
    let retired = store
        .admit_operator_retirement(&parent, requested_at)
        .await
        .unwrap();
    assert_eq!(retired.status, SandboxStatus::Retiring);
    assert_eq!(retired.in_flight_operation().unwrap().op_fence, 2);
    assert_eq!(store.lock().sandbox_events[&parent.id].len(), 1);
}

#[cfg(test)]
mod command_tests;
