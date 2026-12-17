use crate::sandbox::lifecycle::ActiveOpLease;
use crate::sandbox::store::{
    apply_sandbox_lifecycle_command, SandboxLifecycleCommand, SandboxLifecycleCommandApplication,
    SandboxLifecycleCommandDisposition,
};
use crate::sandbox::{Sandbox, SandboxEventKind, SandboxReviveCause, SandboxStatus};

use super::{
    SandboxControl, SandboxControlDisposition, SandboxControlError, SandboxControlFailure,
    SandboxControlRecord, SandboxControlStatus,
};

pub enum SandboxControlPlan {
    Transition {
        sandbox: Box<Sandbox>,
        event: SandboxEventKind,
    },
    NoChange {
        disposition: SandboxControlDisposition,
    },
    Reject(SandboxControlFailure),
}

/// Pure planner shared by every store; an authorization proof is still required
/// when the store commits this plan, so supplying a candidate is not authority.
pub fn plan_sandbox_control(
    record: &SandboxControlRecord,
    current: &Sandbox,
    at: &str,
    lease: Option<ActiveOpLease>,
) -> Result<SandboxControlPlan, SandboxControlError> {
    if let Some(reason) = record.execution_refusal(current, at)? {
        return Ok(SandboxControlPlan::Reject(reason));
    }
    let command = match record.envelope.command {
        SandboxControl::Pause => SandboxLifecycleCommand::pause(
            current.id.clone(),
            current.owner.clone(),
            at.into(),
            None,
        ),
        SandboxControl::Revive => SandboxLifecycleCommand::revive(
            current.id.clone(),
            current.owner.clone(),
            at.into(),
            SandboxReviveCause::ExplicitRequest,
        ),
        SandboxControl::Retire => {
            if matches!(
                current.status,
                SandboxStatus::Retiring | SandboxStatus::Retired
            ) {
                return Ok(SandboxControlPlan::NoChange {
                    disposition: SandboxControlDisposition::AlreadySatisfied,
                });
            }
            let mut next = current.clone();
            let lease = lease.ok_or(SandboxControlError::Conflict)?;
            next.begin_retirement(at.into(), lease)
                .map_err(|_| SandboxControlError::Conflict)?;
            next.validate().map_err(|_| SandboxControlError::Corrupt)?;
            let event = SandboxEventKind::StatusChanged {
                from: current.status,
                to: SandboxStatus::Retiring,
            };
            return Ok(SandboxControlPlan::Transition {
                sandbox: Box::new(next),
                event,
            });
        }
    };
    Ok(
        match apply_sandbox_lifecycle_command(current.clone(), &command, lease)
            .map_err(|_| SandboxControlError::Corrupt)?
        {
            SandboxLifecycleCommandApplication::Commit { sandbox, event, .. } => {
                SandboxControlPlan::Transition {
                    sandbox: Box::new(sandbox),
                    event,
                }
            }
            SandboxLifecycleCommandApplication::Accepted(outcome) => SandboxControlPlan::NoChange {
                disposition: match outcome.disposition {
                    SandboxLifecycleCommandDisposition::AlreadyScheduled => {
                        SandboxControlDisposition::AlreadyScheduled
                    }
                    SandboxLifecycleCommandDisposition::AlreadySatisfied => {
                        SandboxControlDisposition::AlreadySatisfied
                    }
                    SandboxLifecycleCommandDisposition::Scheduled => {
                        return Err(SandboxControlError::Corrupt)
                    }
                },
            },
            SandboxLifecycleCommandApplication::NotEligible(_) => {
                SandboxControlPlan::Reject(SandboxControlFailure::NotEligible)
            }
        },
    )
}

impl SandboxControlRecord {
    /// Validate the admitted target before staging a control in its transaction.
    pub fn execution_refusal(
        &self,
        current: &Sandbox,
        at: &str,
    ) -> Result<Option<SandboxControlFailure>, SandboxControlError> {
        self.validate()?;
        current
            .validate()
            .map_err(|_| SandboxControlError::Corrupt)?;
        if !self.queued() {
            return Err(SandboxControlError::Conflict);
        }
        if self.expired(at)? {
            return Ok(Some(SandboxControlFailure::QueueExpired));
        }
        if current.id != self.envelope.sandbox_id
            || current.created_at != self.envelope.sandbox_created_at
            || current.revision != self.envelope.expected_revision
        {
            return Ok(Some(SandboxControlFailure::TargetChanged));
        }
        Ok(None)
    }

    pub fn rejected(
        &self,
        reason: SandboxControlFailure,
        at: &str,
    ) -> Result<Self, SandboxControlError> {
        self.validate()?;
        if !self.queued() {
            return Err(SandboxControlError::Conflict);
        }
        let mut next = self.clone();
        next.revision = 2;
        next.status = SandboxControlStatus::Rejected {
            at: at.into(),
            reason,
        };
        next.validate()?;
        Ok(next)
    }
}
