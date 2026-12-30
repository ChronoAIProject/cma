//! Durable barrier between recovery admission and old-runtime suspension.

use super::{
    lifecycle::{MajorOpKind, OpExecPhase},
    Sandbox, SandboxModelError, SandboxStatus,
};
use crate::recovery_save_disposition::{
    recovery_attempt_preserved, recovery_save_disposition, RecoverySaveDisposition,
};
use crate::sandbox::ProviderRequest;

pub use crate::unpublished_recovery_records::{
    SandboxUnpublishedRecoveryQuiescence, SandboxUnpublishedRecoveryState,
};
use crate::unpublished_recovery_records::{
    UnpublishedRecoverySource, UnpublishedRecoverySourceView,
};

impl<Request: ProviderRequest> UnpublishedRecoverySource for Sandbox<Request> {
    fn unpublished_recovery_source(&self) -> UnpublishedRecoverySourceView<'_> {
        UnpublishedRecoverySourceView {
            sandbox_id: &self.id,
            owner: &self.owner,
            profile_id: &self.profile.id,
            profile_revision: self.profile.revision,
            profile_digest: &self.profile.digest,
            operation: self.in_flight_operation(),
            home: self.retained_home_recovery(),
            runtime: self.runtime.as_ref(),
            suspended_runtime: self.lifecycle.suspended_runtime.as_deref(),
            reservation: self.lifecycle.runtime_provision.as_ref(),
            generation_high_water: self.lifecycle.runtime_generation_high_water,
        }
    }
}

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Recovery admission and receipt publication require their dedicated
    /// transactions. Generic saves may only retain this authority or retire it.
    // formal: open — Prove the retirement exception and retained recovery equality including the provider plan.
    pub fn validate_unpublished_recovery_save(&self, next: &Self) -> Result<(), SandboxModelError> {
        let retiring = recovery_save_disposition(
            next.status,
            next.lifecycle.unpublished_recovery.is_some(),
        ) == RecoverySaveDisposition::Retiring;
        if !retiring
            && (self.lifecycle.unpublished_recovery != next.lifecycle.unpublished_recovery
                || !crate::failed_provision_record::failed_provision_preserved(
                    self.lifecycle.failed_provision.as_deref(),
                    next.lifecycle.failed_provision.as_deref(),
                )
                || !recovery_attempt_preserved(
                    self.lifecycle.unpublished_recovery_attempted,
                    next.lifecycle.unpublished_recovery_attempted,
                ))
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn validate_unpublished_recovery_successor(
        &self,
        next: &Self,
    ) -> Result<(), SandboxModelError> {
        self.validate_failed_provision_successor(next)?;
        let retiring = matches!(
            next.status,
            SandboxStatus::Retiring | SandboxStatus::Retired
        );
        let published_update = self.in_flight_operation().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::UpdateSandboxImage
                && lease.phase == OpExecPhase::Executing
                && match next.status {
                    SandboxStatus::Active => next.operation_lease() == Some(lease),
                    SandboxStatus::Pausing => next.in_flight_operation().is_some_and(|pause| {
                        self.validate_operation_successor(pause, MajorOpKind::PauseSandbox)
                            .is_ok()
                    }),
                    _ => false,
                }
        }) && next.runtime.as_ref().is_some_and(|runtime| {
            runtime.provision_generation == Some(next.lifecycle.runtime_generation_high_water)
                && self.admitted_runtime_update_target() == Some(runtime.runtime_version.as_str())
                && next.runtime_update_request().is_some_and(|request| {
                    request.target_version == runtime.runtime_version
                        && request.completed_at.is_some()
                        && request.failure.is_none()
                })
        });
        let finishes_incident = retiring || published_update;
        if self.lifecycle.unpublished_recovery_attempted
            && !next.lifecycle.unpublished_recovery_attempted
            && !finishes_incident
        {
            return Err(invalid());
        }
        let Some(current) = &self.lifecycle.unpublished_recovery else {
            return Ok(());
        };
        match &next.lifecycle.unpublished_recovery {
            Some(after)
                if after.operation_id == current.operation_id
                    && after.admitted_at == current.admitted_at
                    && after.identity == current.identity
                    && after.reserved_predecessor == current.reserved_predecessor
                    && after.proof == current.proof
                    && current
                        .quiescence
                        .as_ref()
                        .is_none_or(|receipt| after.quiescence.as_ref() == Some(receipt)) =>
            {
                Ok(())
            }
            None if retiring
                || (current.quiescence.is_some()
                    && (published_update || next.lifecycle.unpublished_recovery_attempted)
                    && next
                        .runtime
                        .as_ref()
                        .and_then(|binding| binding.provision_generation)
                        .is_some_and(|generation| {
                            generation > current.proof.runtime_generation
                        })) =>
            {
                Ok(())
            }
            _ => Err(invalid()),
        }
    }

    /// Call before provider suspension or allocation; ordinary lifecycles pass.
    pub fn require_unpublished_runtime_quiescence(&self) -> Result<(), SandboxModelError> {
        if let Some(recovery) = &self.lifecycle.unpublished_recovery {
            recovery.validate_for(self)?;
            if recovery.quiescence.is_none() {
                return Err(invalid());
            }
        }
        Ok(())
    }

    /// Persist this as its own lifecycle transaction before any suspension I/O.
    pub fn complete_unpublished_runtime_quiescence(
        &mut self,
        receipt: SandboxUnpublishedRecoveryQuiescence,
        holder: &str,
        fence: u64,
        at: String,
    ) -> Result<(), SandboxModelError> {
        self.validate()?;
        let now = cma_types::seconds_from_rfc3339(&at).ok_or_else(invalid)?;
        let now_ms = i64::try_from(now)
            .ok()
            .and_then(|seconds| seconds.checked_mul(1000))
            .ok_or_else(invalid)?;
        let lease = self.in_flight_operation().ok_or_else(invalid)?;
        if lease.op_kind != MajorOpKind::UpdateSandboxImage
            || lease.phase != OpExecPhase::Executing
            || lease.owner_member != holder
            || lease.op_fence != fence
            || lease.op_id != receipt.operation_id
            || now_ms >= lease.lease_until_ms
            || now_ms >= lease.deadline_at_ms
            || self.runtime.is_some()
            || self.lifecycle.suspended_runtime.is_none()
            || self.lifecycle.runtime_provision.is_some()
            || cma_types::seconds_from_rfc3339(&self.updated_at).is_none_or(|updated| now < updated)
            || cma_types::seconds_from_rfc3339(&receipt.completed_at)
                .is_none_or(|completed| completed > now)
        {
            return Err(invalid());
        }
        let mut next = self.clone();
        let recovery = next
            .lifecycle
            .unpublished_recovery
            .as_mut()
            .ok_or_else(invalid)?;
        recovery.validate_receipt(&receipt)?;
        if recovery
            .quiescence
            .as_ref()
            .is_some_and(|held| held != &receipt)
        {
            return Err(invalid());
        }
        recovery.quiescence = Some(receipt);
        next.revision = self.revision.checked_add(1).ok_or_else(invalid)?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }
}

const fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.unpublished_runtime_recovery.quiescence")
}
