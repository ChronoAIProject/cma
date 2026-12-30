use std::sync::Arc;

use super::lifecycle_command::{
    apply_sandbox_lifecycle_command, SandboxLifecycleCommandApplication,
};
use super::{
    SandboxLifecycleCommand, SandboxLifecycleCommandDisposition, SandboxLifecycleCommandOutcome,
    SandboxLifecycleCommandResult, SandboxStore, SandboxStoreError, SandboxTransaction,
    SandboxTransactionStore,
};
use crate::resource_access::ResourceAccessSnapshot;
use crate::sandbox::agent_io::CommandRevivalAuthorization;
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::{Sandbox, SandboxEventKind, SandboxReviveCause, SandboxStatus};

/// Scheduling performs no runtime IO. Once the transaction commits, cancellation
/// of the requesting worker cannot cancel or repeat the accepted lifecycle work.
#[async_trait::async_trait]
pub trait CommandRevivalStore: Send + Sync {
    async fn schedule_command_revival(
        &self,
        authorization: Arc<CommandRevivalAuthorization>,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError>;

    async fn schedule_command_revival_with_snapshot(
        &self,
        authorization: Arc<CommandRevivalAuthorization>,
        initial_snapshot: ResourceAccessSnapshot,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError>;
}

#[async_trait::async_trait]
impl<T: SandboxStore + SandboxTransactionStore + Send + Sync> CommandRevivalStore for T {
    async fn schedule_command_revival(
        &self,
        authorization: Arc<CommandRevivalAuthorization>,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError> {
        schedule_command_revival_inner(self, authorization, None).await
    }

    async fn schedule_command_revival_with_snapshot(
        &self,
        authorization: Arc<CommandRevivalAuthorization>,
        initial_snapshot: ResourceAccessSnapshot,
    ) -> Result<SandboxLifecycleCommandResult, SandboxStoreError> {
        schedule_command_revival_inner(self, authorization, Some(initial_snapshot)).await
    }
}

async fn schedule_command_revival_inner<T: SandboxStore + SandboxTransactionStore + Send + Sync>(
    store: &T,
    authorization: Arc<CommandRevivalAuthorization>,
    mut initial_snapshot: Option<ResourceAccessSnapshot>,
) -> Result<SandboxLifecycleCommandResult, SandboxStoreError> {
    for _ in 0..16 {
        let snapshot = match initial_snapshot.take() {
            Some(snapshot) => {
                authorization
                    .validate_snapshot(&snapshot)
                    .map_err(|_| SandboxStoreError::Conflict)?;
                snapshot
            }
            None => authorization
                .current_snapshot()
                .await
                .map_err(|_| SandboxStoreError::Conflict)?,
        };
        let current = snapshot.lineage.sandbox;
        current
            .validate()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let admission = if current.status == SandboxStatus::Paused {
            store.command_revival_admission(&current).await?
        } else {
            None
        };
        let now = admission
            .as_ref()
            .map_or_else(std::time::SystemTime::now, |(_, at)| *at);
        let at = crate::rfc3339_at(now);
        let at_ms = i64::try_from(
            now.duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
        )
        .map_err(|_| SandboxStoreError::InvalidTransaction("invalid revival time"))?;
        let application = plan_revival(current, &at, at_ms, admission.map(|(member, _)| member))?;
        let SandboxLifecycleCommandApplication::Commit {
            expected_revision,
            sandbox,
            event,
        } = application
        else {
            // This result has no lifecycle effect. Every mutation, including
            // cancellation of a pause, rechecks the actual ledger in commit.
            authorization
                .require_current()
                .map_err(|_| SandboxStoreError::Conflict)?;
            return Ok(application.result());
        };
        match store
            .commit_command_revival(SandboxTransaction::SaveSandboxAndAppend {
                command_revival: Some(authorization.clone()),
                released_runtime: None,
                expected_revision,
                sandbox: Box::new(sandbox),
                event_at: at,
                event,
            })
            .await
        {
            Ok(sandbox) => {
                return Ok(SandboxLifecycleCommandResult::Accepted(
                    SandboxLifecycleCommandOutcome {
                        sandbox,
                        disposition: SandboxLifecycleCommandDisposition::Scheduled,
                    },
                ))
            }
            Err(SandboxStoreError::Conflict | SandboxStoreError::SequenceConflict) => {
                tokio::task::yield_now().await
            }
            Err(error) => return Err(error),
        }
    }
    Err(SandboxStoreError::Conflict)
}

/// A command revival proof cannot be reused to pause, rotate credentials, change
/// services or otherwise edit the parent. Stores re-run the existing planner.
pub fn validate_command_revival_transition(
    current: &Sandbox,
    candidate: &Sandbox,
    at: &str,
    event: &SandboxEventKind,
    routed_member: Option<String>,
) -> Result<(), SandboxStoreError> {
    current
        .validate()
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
    let floor_ms = crate::seconds_from_rfc3339(at)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| seconds.checked_mul(1_000))
        .ok_or(SandboxStoreError::InvalidTransaction(
            "invalid revival time",
        ))?;
    let budget_ms = i64::try_from(MajorOpKind::ReviveSandbox.hard_deadline().as_millis())
        .map_err(|_| SandboxStoreError::InvalidTransaction("invalid revival time"))?;
    let at_ms = candidate
        .operation_lease()
        .and_then(|lease| lease.deadline_at_ms.checked_sub(budget_ms))
        .filter(|&ms| {
            current.status == SandboxStatus::Paused && ms >= floor_ms && ms < floor_ms + 1_000
        })
        .unwrap_or(floor_ms);
    let SandboxLifecycleCommandApplication::Commit {
        expected_revision,
        sandbox,
        event: expected_event,
    } = plan_revival(current.clone(), at, at_ms, routed_member)?
    else {
        return Err(SandboxStoreError::Conflict);
    };
    if expected_revision != current.revision || &sandbox != candidate || &expected_event != event {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

fn plan_revival(
    current: Sandbox,
    at: &str,
    at_ms: i64,
    routed_member: Option<String>,
) -> Result<SandboxLifecycleCommandApplication, SandboxStoreError> {
    let command = revival(&current, at);
    let lease = revival_lease(&current, at_ms, routed_member)?;
    let fresh = lease.is_some();
    let mut application = apply_sandbox_lifecycle_command(current, &command, lease)?;
    if let (true, SandboxLifecycleCommandApplication::Commit { sandbox, .. }) =
        (fresh, &mut application)
    {
        // The shared retained Revive writer reserves the next runtime generation.
        let generation = sandbox.lifecycle.runtime_generation_high_water;
        sandbox.lifecycle.runtime_generation_high_water = generation
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
    }
    Ok(application)
}

fn revival(current: &Sandbox, at: &str) -> SandboxLifecycleCommand {
    SandboxLifecycleCommand::revive(
        current.id.clone(),
        current.owner.clone(),
        at.into(),
        SandboxReviveCause::AgentMessage,
    )
}

fn revival_lease(
    current: &Sandbox,
    at_ms: i64,
    routed_member: Option<String>,
) -> Result<Option<ActiveOpLease>, SandboxStoreError> {
    if current.status != SandboxStatus::Paused {
        return Ok(None);
    }
    // The writer independently resolves placement before accepting the plan.
    ActiveOpLease::successor(
        current.operation_lease(),
        format!("{}:command-revival:{}", current.id, current.revision),
        MajorOpKind::ReviveSandbox,
        routed_member.unwrap_or_else(|| "unclaimed".into()),
        at_ms,
    )
    .map(Some)
    .ok_or(SandboxStoreError::Conflict)
}
