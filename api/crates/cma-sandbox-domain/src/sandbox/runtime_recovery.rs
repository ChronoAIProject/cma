//! Aggregate transitions after exact runtime absence has been established.

use crate::sandbox::ProviderRequest;

use super::{
    Agent, Sandbox, SandboxInterruption, SandboxInterruptionCause, SandboxModelError,
    SandboxRecoveryPause, SandboxReviveFailureClass, SandboxRotationIdentity, SandboxStatus,
    SandboxWorkState,
};
use crate::lifecycle::{ActiveOpLease, MajorOpKind};

impl<Request: ProviderRequest> Sandbox<Request> {
    pub fn runtime_loss_operation_id(&self, revision: u64) -> String {
        format!("runtime-loss:{}:{revision}", self.id)
    }

    pub fn is_runtime_loss_revive(&self, lease: &ActiveOpLease) -> bool {
        lease.op_kind == MajorOpKind::ReviveSandbox
            && lease.op_id.rsplit_once(':').is_some_and(|(_, revision)| {
                revision.parse::<u64>().is_ok_and(|revision| {
                    revision <= self.revision
                        && lease.op_id == self.runtime_loss_operation_id(revision)
                })
            })
    }

    pub fn runtime_loss_retains_home(&self) -> bool {
        self.credential.current.is_some()
            && self
                .lifecycle
                .home
                .as_ref()
                .is_some_and(|home| home.attachment().is_some())
    }

    /// Unbound provisioning/recovery steps are intentional and are not runtime loss.
    pub fn requires_runtime_loss_recovery(&self) -> bool {
        // A just-assigned warm runtime has not delivered user credentials or
        // started child creation. Its provisioning worker reserves a replacement
        // generation; checkpoint-based recovery would incorrectly fail it.
        if self.status == SandboxStatus::Provisioning
            && self.in_flight_operation().is_some_and(|lease| {
                matches!(
                    lease.op_kind,
                    MajorOpKind::ClaimPreparedSandbox | MajorOpKind::ProvisionSandbox
                )
            })
            && self.credential.key_generation == 0
            && !self.credential.delivered
            && self.credential.current.is_none()
            && self.credential.pending.is_none()
        {
            return false;
        }
        self.status == SandboxStatus::Active
            || (self.runtime.is_some()
                && matches!(
                    self.status,
                    SandboxStatus::Provisioning
                        | SandboxStatus::Pausing
                        | SandboxStatus::Reviving
                        | SandboxStatus::Rotating
                        | SandboxStatus::Retiring
                ))
    }

    /// Reset runtime authority while preserving checkpoint history and lifecycle purpose.
    #[cfg(test)]
    pub fn recover_runtime_loss(
        &mut self,
        recovered_agents: &[Agent],
        retain_runtime: bool,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.recover_runtime_loss_with_cause(
            recovered_agents,
            retain_runtime,
            SandboxInterruptionCause::RuntimeUnavailable,
            at,
        )
    }

    /// Reset runtime authority while recording the exact observed interruption cause.
    pub fn recover_runtime_loss_with_cause(
        &mut self,
        recovered_agents: &[Agent],
        retain_runtime: bool,
        cause: SandboxInterruptionCause,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        if !self.requires_runtime_loss_recovery() || cma_types::seconds_from_rfc3339(&at).is_none()
        {
            return Err(invalid_recovery());
        }
        let mut next = self.clone();
        next.lifecycle.checkpoint_capture = None;
        next.runtime = None;
        next.work = SandboxWorkState {
            authority_protocol: self.work.authority_protocol,
            execution: self.work.execution,
            prepared_installation_digest: self.work.prepared_installation_digest.clone(),
            retirement_credential_recovery: self.work.retirement_credential_recovery,
            next_fence: self.work.next_fence,
            ..SandboxWorkState::settled(at.clone())
        };
        if self.status == SandboxStatus::Retiring {
            // Runtime absence settles process authority, but snapshot and home
            // deletion remain durable retirement work.
            next.lifecycle.cancel_operation();
            next.updated_at = at;
            next.revision = self.revision.checked_add(1).ok_or_else(invalid_recovery)?;
            next.validate()?;
            *self = next;
            return Ok(());
        }
        next.lifecycle.interruption = Some(SandboxInterruption {
            cause,
            detected_at: at.clone(),
            memory_limit_mib: self.profile.content.memory_mib,
        });
        if self.runtime_loss_retains_home() {
            if retain_runtime {
                // Preserve storage-owning authority until the old incarnation is quiescent.
                next.lifecycle.suspended_runtime =
                    Some(Box::new(self.runtime.clone().ok_or_else(invalid_recovery)?));
            }
            next.recover_retained_home(self, recovered_agents, &at)?;
        } else {
            // Keep archive metadata for historical reads. Only a verified retained
            // home can provide authority for a new runtime.
            next.lifecycle.cancel_operation();
            next.transition(
                SandboxStatus::Failed,
                at.clone(),
                Some(SandboxReviveFailureClass::RuntimeLost.typed_failure(
                    "the sandbox runtime was lost without a recoverable retained home",
                )),
            )?;
        }
        next.updated_at = at;
        next.revision = self.revision.checked_add(1).ok_or_else(invalid_recovery)?;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

impl<Request: ProviderRequest> Sandbox<Request> {
    fn recover_retained_home(
        &mut self,
        previous: &Sandbox<Request>,
        agents: &[Agent],
        at: &str,
    ) -> Result<(), SandboxModelError> {
        let in_flight = previous.in_flight_operation();
        let mut home = self
            .lifecycle
            .select_home_recovery()?
            .ok_or_else(invalid_recovery)?;
        home.resume_pause =
            if in_flight.is_some_and(|lease| lease.op_kind == MajorOpKind::PauseSandbox) {
                Some(SandboxRecoveryPause {
                    notice: previous.lifecycle.paused_notice.clone(),
                })
            } else {
                previous
                    .retained_home_recovery()
                    .and_then(|source| source.resume_pause.clone())
            };
        let kind = if previous.status == SandboxStatus::Rotating {
            previous
                .admitted_runtime_update_target()
                .ok_or_else(invalid_recovery)?;
            SandboxRotationIdentity::capture(previous, agents)?;
            MajorOpKind::UpdateSandboxImage
        } else {
            if self.status != SandboxStatus::Reviving {
                self.transition(SandboxStatus::Reviving, at.into(), None)?;
            }
            MajorOpKind::ReviveSandbox
        };
        let admitted_at_ms = cma_types::seconds_from_rfc3339(at)
            .and_then(|seconds| i64::try_from(seconds).ok())
            .and_then(|seconds| seconds.checked_mul(1000))
            .ok_or_else(invalid_recovery)?;
        let lease = match in_flight.filter(|lease| lease.op_kind == kind) {
            // Exact runtime loss authorizes revoking the worker's write fence.
            // Keep the original operation and effect keys through this handoff.
            Some(lease) if lease.owner_member != "unclaimed" => {
                lease.take_over("unclaimed".into(), admitted_at_ms)
            }
            Some(lease) if admitted_at_ms >= lease.lease_until_ms => {
                lease.reacquire_expired(admitted_at_ms)
            }
            Some(lease) => Some(lease.clone()),
            None => {
                let next_revision = previous
                    .revision
                    .checked_add(1)
                    .ok_or_else(invalid_recovery)?;
                self.lifecycle.cancel_operation();
                ActiveOpLease::successor(
                    previous.operation_lease(),
                    self.runtime_loss_operation_id(next_revision),
                    kind,
                    "unclaimed".into(),
                    admitted_at_ms,
                )
            }
        }
        .ok_or_else(invalid_recovery)?;
        self.lifecycle.home_recovery = Some(home);
        self.hydrate_operation_lease(Some(lease));
        self.lifecycle.paused_notice = Some(
            "Your sandbox runtime was interrupted. Your saved environment and original conversations are being reconnected.".into(),
        );
        Ok(())
    }
}

const fn invalid_recovery() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.runtime_loss_recovery")
}
