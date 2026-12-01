//! Atomic, origin-bound commands used by Trigger Launch orchestration.

use async_trait::async_trait;

use crate::ids::{SandboxId, SubjectId};
use crate::sandbox::launch_recovery::valid_launch_id;
use crate::seconds_from_rfc3339;

use super::lifecycle_command::memory_lifecycle_lease;
use super::{
    apply_sandbox_lifecycle_command, InMemorySandboxStore, SandboxLifecycleCommand,
    SandboxLifecycleCommandApplication, SandboxLifecycleCommandDisposition, SandboxStore,
    SandboxStoreError, SandboxTransaction, SandboxTransactionStore,
};
use crate::sandbox::lifecycle::MajorOpKind;
use crate::sandbox::{Sandbox, SandboxEventKind, SandboxReviveCause, SandboxStatus};

const COMMAND_CAS_ATTEMPTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxLaunchCommandKind {
    RepairServiceGrant,
    Revive { reused: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxLaunchCommand {
    pub sandbox_id: SandboxId,
    pub owner: SubjectId,
    pub launch_id: String,
    pub requested_at: String,
    pub kind: SandboxLaunchCommandKind,
}

impl SandboxLaunchCommand {
    pub fn repair_service_grant(
        sandbox_id: SandboxId,
        owner: SubjectId,
        launch_id: String,
        requested_at: String,
    ) -> Self {
        Self {
            sandbox_id,
            owner,
            launch_id,
            requested_at,
            kind: SandboxLaunchCommandKind::RepairServiceGrant,
        }
    }

    pub fn revive(
        sandbox_id: SandboxId,
        owner: SubjectId,
        launch_id: String,
        requested_at: String,
        reused: bool,
    ) -> Self {
        Self {
            sandbox_id,
            owner,
            launch_id,
            requested_at,
            kind: SandboxLaunchCommandKind::Revive { reused },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxLaunchCommandDisposition {
    Scheduled,
    AlreadyScheduled,
    AlreadySatisfied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxLaunchCommandOutcome {
    pub sandbox: Sandbox,
    pub disposition: SandboxLaunchCommandDisposition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxLaunchCommandResult {
    Accepted(SandboxLaunchCommandOutcome),
    OriginMismatch,
    NotEligible(Sandbox),
}

#[async_trait]
pub trait SandboxLaunchCommandStore: Send + Sync {
    async fn schedule_sandbox_launch_command(
        &self,
        command: SandboxLaunchCommand,
    ) -> Result<SandboxLaunchCommandResult, SandboxStoreError>;
}

#[async_trait]
impl SandboxLaunchCommandStore for InMemorySandboxStore {
    async fn schedule_sandbox_launch_command(
        &self,
        command: SandboxLaunchCommand,
    ) -> Result<SandboxLaunchCommandResult, SandboxStoreError> {
        validate_command(&command)?;
        for _ in 0..COMMAND_CAS_ATTEMPTS {
            let current = self
                .get_sandbox(&command.sandbox_id)
                .await?
                .filter(|sandbox| sandbox.owner == command.owner)
                .ok_or(SandboxStoreError::NotFound)?;
            current.validate().map_err(|error| {
                SandboxStoreError::Corrupt(format!("stored sandbox is invalid: {error}"))
            })?;
            if !origin_matches(&current, &command) {
                return Ok(SandboxLaunchCommandResult::OriginMismatch);
            }
            let application = match command.kind {
                SandboxLaunchCommandKind::RepairServiceGrant => {
                    apply_repair(self, current, &command).await?
                }
                SandboxLaunchCommandKind::Revive { .. } => apply_revive(current, &command)?,
            };
            let PendingApplication::Commit {
                expected_revision,
                sandbox,
                event,
            } = application
            else {
                return Ok(application.result());
            };
            match self
                .commit(SandboxTransaction::SaveSandboxAndAppend {
                    command_revival: None,
                    released_runtime: None,
                    expected_revision,
                    sandbox: Box::new(sandbox.clone()),
                    event_at: command.requested_at.clone(),
                    event,
                })
                .await
            {
                Ok(()) => {
                    return Ok(SandboxLaunchCommandResult::Accepted(
                        SandboxLaunchCommandOutcome {
                            sandbox,
                            disposition: SandboxLaunchCommandDisposition::Scheduled,
                        },
                    ));
                }
                Err(SandboxStoreError::Conflict | SandboxStoreError::SequenceConflict) => {
                    tokio::task::yield_now().await;
                }
                Err(error) => return Err(error),
            }
        }
        Err(SandboxStoreError::Conflict)
    }
}

enum PendingApplication {
    Commit {
        expected_revision: u64,
        sandbox: Sandbox,
        event: SandboxEventKind,
    },
    Accepted(SandboxLaunchCommandOutcome),
    NotEligible(Sandbox),
}

impl PendingApplication {
    fn result(self) -> SandboxLaunchCommandResult {
        match self {
            Self::Accepted(outcome) => SandboxLaunchCommandResult::Accepted(outcome),
            Self::NotEligible(sandbox) => SandboxLaunchCommandResult::NotEligible(sandbox),
            Self::Commit { .. } => unreachable!("commits are handled before result projection"),
        }
    }
}

async fn apply_repair(
    store: &impl SandboxTransactionStore,
    current: Sandbox,
    command: &SandboxLaunchCommand,
) -> Result<PendingApplication, SandboxStoreError> {
    if current.is_post_install_repair_replay() {
        let disposition = if current.status == SandboxStatus::Active {
            SandboxLaunchCommandDisposition::AlreadySatisfied
        } else {
            SandboxLaunchCommandDisposition::AlreadyScheduled
        };
        return Ok(accepted(current, disposition));
    }
    if !current.service_grant_failure_is_repairable() {
        return Ok(PendingApplication::NotEligible(current));
    }
    let lease = store
        .launch_grant_repair_lease(&current, &command.launch_id, &command.requested_at)
        .await?;
    let expected_revision = current.revision;
    let mut sandbox = current.clone();
    let lease = memory_lifecycle_lease(
        &current,
        MajorOpKind::ProvisionSandbox,
        &command.requested_at,
    )?;
    sandbox
        .repair_service_grant_failure(&command.launch_id, command.requested_at.clone(), lease)
        .map_err(|error| {
            SandboxStoreError::Corrupt(format!("repaired sandbox is invalid: {error}"))
        })?;
    Ok(PendingApplication::Commit {
        expected_revision,
        event: SandboxEventKind::StatusChanged {
            from: SandboxStatus::Failed,
            to: sandbox.status,
        },
        sandbox,
    })
}

fn apply_revive(
    current: Sandbox,
    command: &SandboxLaunchCommand,
) -> Result<PendingApplication, SandboxStoreError> {
    if !matches!(
        current.status,
        SandboxStatus::Pausing
            | SandboxStatus::Reviving
            | SandboxStatus::Active
            | SandboxStatus::Paused
    ) {
        return Ok(PendingApplication::NotEligible(current));
    }
    let revive = SandboxLifecycleCommand::revive(
        command.sandbox_id.clone(),
        command.owner.clone(),
        command.requested_at.clone(),
        SandboxReviveCause::TriggerLaunch,
    );
    let lease = (current.status == SandboxStatus::Paused)
        .then(|| {
            memory_lifecycle_lease(&current, MajorOpKind::ReviveSandbox, &command.requested_at)
        })
        .transpose()?;
    Ok(
        match apply_sandbox_lifecycle_command(current, &revive, lease)? {
            SandboxLifecycleCommandApplication::Commit {
                expected_revision,
                sandbox,
                event,
            } => PendingApplication::Commit {
                expected_revision,
                sandbox,
                event,
            },
            SandboxLifecycleCommandApplication::NotEligible(sandbox) => {
                PendingApplication::NotEligible(sandbox)
            }
            SandboxLifecycleCommandApplication::Accepted(outcome) => {
                let disposition = match outcome.disposition {
                    SandboxLifecycleCommandDisposition::AlreadySatisfied => {
                        SandboxLaunchCommandDisposition::AlreadySatisfied
                    }
                    SandboxLifecycleCommandDisposition::AlreadyScheduled => {
                        SandboxLaunchCommandDisposition::AlreadyScheduled
                    }
                    SandboxLifecycleCommandDisposition::Scheduled => {
                        return Err(SandboxStoreError::Corrupt(
                            "planned revival reported an uncommitted lease".into(),
                        ))
                    }
                };
                accepted(outcome.sandbox, disposition)
            }
        },
    )
}

fn accepted(sandbox: Sandbox, disposition: SandboxLaunchCommandDisposition) -> PendingApplication {
    PendingApplication::Accepted(SandboxLaunchCommandOutcome {
        sandbox,
        disposition,
    })
}

fn origin_matches(sandbox: &Sandbox, command: &SandboxLaunchCommand) -> bool {
    match command.kind {
        SandboxLaunchCommandKind::RepairServiceGrant
        | SandboxLaunchCommandKind::Revive { reused: false } => {
            sandbox.has_exact_launch_origin(&command.launch_id)
        }
        SandboxLaunchCommandKind::Revive { reused: true } => {
            sandbox.has_structurally_valid_origin()
        }
    }
}

fn validate_command(command: &SandboxLaunchCommand) -> Result<(), SandboxStoreError> {
    if command.sandbox_id.as_str().trim().is_empty()
        || command.owner.as_str().trim().is_empty()
        || !valid_launch_id(&command.launch_id)
        || seconds_from_rfc3339(&command.requested_at).is_none()
    {
        return Err(SandboxStoreError::InvalidTransaction(
            "sandbox launch command is invalid",
        ));
    }
    Ok(())
}
