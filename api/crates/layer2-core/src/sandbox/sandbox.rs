pub use cma_sandbox_domain::runtime_binding::RuntimeBinding;
use cma_sandbox_domain::sandbox_entry_validation::{sandbox_entry_header, SandboxEntryRefusal};
use cma_sandbox_domain::sandbox_operation::operation_owns_work;
use cma_sandbox_domain::sandbox_validation::{
    sandbox_tail, SandboxHeaderRefusal, SandboxTailRefusal,
};
use cma_sandbox_domain::sandbox_validation_order::{
    sandbox_validation_order, SandboxValidationStage,
};
use serde::{Deserialize, Serialize};

use crate::ids::{SandboxId, SubjectId};
use crate::profiles::SandboxProfileSnapshot;

use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::{
    SandboxCredentialState, SandboxLifecycleMetadata, SandboxModelError, SandboxOrigin,
    SandboxStatus, SandboxWorkState,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxLimits {
    pub max_workspaces: u8,
    pub max_agents_per_workspace: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypedFailure {
    pub class: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxLifecycleBlocker {
    NotActive,
    NotPaused,
    CheckpointInProgress,
    WorkInProgress,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sandbox {
    pub id: SandboxId,
    pub owner: SubjectId,
    pub name: String,
    pub origin: SandboxOrigin,
    pub profile: SandboxProfileSnapshot,
    pub status: SandboxStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<TypedFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<RuntimeBinding>,
    pub credential: SandboxCredentialState,
    pub work: SandboxWorkState,
    pub limits: SandboxLimits,
    #[serde(default)]
    pub lifecycle: SandboxLifecycleMetadata,
    pub last_activity_at: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purge_after: Option<String>,
    pub revision: u64,
}

impl Sandbox {
    /// Read the stored operation identity and fence, including after settlement.
    pub fn operation_lease(&self) -> Option<&ActiveOpLease> {
        self.lifecycle.op_lease.as_ref()
    }

    /// Attach the lease verified against this Sandbox by the persistence adapter.
    pub fn hydrate_operation_lease(&mut self, lease: Option<ActiveOpLease>) {
        if self.lifecycle.op_lease != lease {
            self.lifecycle.committed_revive_failure = None;
        }
        self.lifecycle.op_lease = lease;
    }

    /// The lease is retained at settlement. The aggregate status identifies
    /// whether this operation can still own work, including after expiry.
    // formal: blocked — Return the stored lease only while this status still holds its operation. | cross-crate call | Pass the stored lease kind and current status to cma_sandbox_domain::sandbox_operation::operation_owns_work. | sandbox::lifecycle_tests::pause_reserves_one_numbered_operation_and_retains_home_identity
    pub fn in_flight_operation(&self) -> Option<&ActiveOpLease> {
        let lease = self.operation_lease()?;
        operation_owns_work(self.status, lease.op_kind).then_some(lease)
    }

    /// Check the exact next fence and the original execution deadline.
    // formal: blocked — Test the actual prior and staged lease for the requested kind. | cross-crate call | Pass the actual previous lease and requested kind to cma_sandbox_domain::lease::ActiveOpLease::is_admission_successor on the proposed lease. | sandbox::lifecycle_tests::lifecycle_admission_refuses_missing_home_and_wrong_operation
    pub fn validate_operation_successor(
        &self,
        lease: &ActiveOpLease,
        kind: MajorOpKind,
    ) -> Result<(), SandboxModelError> {
        if !lease.is_admission_successor(self.operation_lease(), kind) {
            return Err(SandboxModelError::invalid_value("sandbox.operation_lease"));
        }
        Ok(())
    }

    /// The pinned image to apply after the current same-image revival.
    pub fn pending_followup_update(&self) -> Option<&str> {
        self.lifecycle
            .pending_followup_update
            .as_ref()
            .map(super::lifecycle::PendingFollowupUpdate::as_str)
    }

    /// Load the follow-up pin from the verified lifecycle metadata for this Sandbox.
    pub fn hydrate_pending_followup_update(
        &mut self,
        stored: Option<String>,
    ) -> Result<(), SandboxModelError> {
        self.lifecycle.pending_followup_update = stored
            .map(super::lifecycle::PendingFollowupUpdate::try_from)
            .transpose()?;
        Ok(())
    }

    // formal: open — Return the first refusal across the eight retained Sandbox stages. | Concrete Layer 2 validators and provider records | The Domain order rule stops on the first error. The concrete stage calls still require containing qualification. | sandbox::lifecycle_tests::sandbox_validation_returns_the_first_invalid_retained_stage
    pub fn validate(&self) -> Result<(), SandboxModelError> {
        use SandboxValidationStage::*;
        sandbox_validation_order(|stage| match stage {
            Header => self.validate_header(),
            RetirementRecovery => self.validate_retirement_recovery(),
            CredentialAndWork => self.validate_credential_and_work(),
            ServiceAccess => self.validate_service_access(),
            Lifecycle => self.lifecycle.validate(self),
            RuntimeGeneration => self.validate_runtime_generation(),
            CheckpointCapture => self.validate_checkpoint_capture(),
            Tail => self.validate_tail(),
        })
    }

    // formal: blocked — Validate saved execution bounds and the original Sandbox header. | cross-crate call | Pass the original bounds and header fields to cma_sandbox_domain::sandbox_entry_validation::sandbox_entry_header and map its exact refusal. | sandbox::lifecycle_tests::sandbox_validation_returns_the_first_invalid_retained_stage
    fn validate_header(&self) -> Result<(), SandboxModelError> {
        sandbox_entry_header(
            self.work.execution.map(|execution| {
                (
                    execution.command_timeout_seconds,
                    execution.total_timeout_seconds,
                    execution.clone_depth,
                )
            }),
            &self.name,
            self.limits.max_workspaces,
            self.limits.max_agents_per_workspace,
            self.revision,
            self.status,
            self.failure.as_ref(),
        )
        .map_err(|refusal| {
            SandboxModelError::invalid_value(match refusal {
                SandboxEntryRefusal::Execution => "provisioning.execution",
                SandboxEntryRefusal::Header(SandboxHeaderRefusal::Name) => "sandbox.name",
                SandboxEntryRefusal::Header(SandboxHeaderRefusal::Limits) => "sandbox.limits",
                SandboxEntryRefusal::Header(SandboxHeaderRefusal::Revision) => "sandbox.revision",
                SandboxEntryRefusal::Header(SandboxHeaderRefusal::Failure) => "sandbox.failure",
            })
        })
    }

    // formal: blocked — Validate recorded retirement credential authority. | cross-crate call | Pass the original status, held lease, credential source and recovery to cma_sandbox_domain::sandbox_credential_validation::sandbox_retirement_recovery. | sandbox::lifecycle_tests::sandbox_validation_returns_the_first_invalid_retained_stage
    fn validate_retirement_recovery(&self) -> Result<(), SandboxModelError> {
        use cma_sandbox_domain::sandbox_credential_validation::sandbox_retirement_recovery;

        let recovery = self.work.retirement_credential_recovery.as_ref();
        if !sandbox_retirement_recovery(
            self.status,
            recovery.and_then(|_| self.in_flight_operation()),
            self.credential.source.is_managed(),
            recovery.map(|recovery| recovery.observe()),
        ) {
            return Err(SandboxModelError::invalid_value(
                "sandbox.work.retirement_credential_recovery",
            ));
        }
        Ok(())
    }

    // formal: open — Validate the original credential before the fence and installation digest. | Layer 2 credential observation | The credential check runs before cma_sandbox_domain::sandbox_credential_validation::sandbox_credential_work. The combined caller still needs qualification. | sandbox::lifecycle_tests::retained_credential_validation_uses_the_original_connection_and_provider_keys
    fn validate_credential_and_work(&self) -> Result<(), SandboxModelError> {
        use cma_sandbox_domain::sandbox_credential_validation::sandbox_credential_work;

        if !self.credential.validate()
            || !sandbox_credential_work(
                self.work.next_fence,
                self.work.prepared_installation_digest.as_deref(),
            )
        {
            return Err(SandboxModelError::invalid_value(
                "sandbox.credential_or_work",
            ));
        }
        Ok(())
    }

    // formal: blocked — Check paused runtime and original retirement stamps. | cross-crate call | Pass the original status, runtime and stamps to cma_sandbox_domain::sandbox_validation::sandbox_tail and map its exact refusal. | sandbox::lifecycle_tests::sandbox_validation_returns_the_first_invalid_retained_stage
    fn validate_tail(&self) -> Result<(), SandboxModelError> {
        sandbox_tail(
            self.status,
            self.runtime.as_ref(),
            self.retired_at.as_deref(),
            self.purge_after.as_deref(),
        )
        .map_err(|refusal| {
            SandboxModelError::invalid_value(match refusal {
                SandboxTailRefusal::Runtime => "sandbox.runtime",
                SandboxTailRefusal::Retirement => "sandbox.retired_at",
                SandboxTailRefusal::Purge => "sandbox.purge_after",
            })
        })
    }

    pub fn transition(
        &mut self,
        next: SandboxStatus,
        at: String,
        failure: Option<TypedFailure>,
    ) -> Result<(), SandboxModelError> {
        if (next == SandboxStatus::Failed) != failure.is_some() {
            return Err(SandboxModelError::invalid_value("sandbox.failure"));
        }
        let status = self.status.transition(next)?;
        let revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("sandbox.revision"))?;
        self.status = status;
        self.failure = failure;
        self.updated_at = at.clone();
        if next == SandboxStatus::Retired {
            self.retired_at = Some(at);
        }
        self.revision = revision;
        Ok(())
    }

    pub fn begin_retirement(
        &mut self,
        at: String,
        lease: ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        use super::lifecycle::{admit, AdmissionDecision, AdmissionRequest, AdmissionState};

        if self.status == SandboxStatus::Retiring && self.in_flight_operation() == Some(&lease) {
            return self.validate();
        }
        if !matches!(
            admit(AdmissionState::new(self.status), AdmissionRequest::Retire),
            AdmissionDecision::Admit | AdmissionDecision::Preempt
        ) {
            return Err(SandboxModelError::invalid_value("sandbox.retirement"));
        }
        self.validate_operation_successor(&lease, MajorOpKind::RetireSandbox)?;
        let mut next = self.clone();
        next.lifecycle.cancel_operation();
        next.hydrate_pending_followup_update(None)?;
        next.lifecycle.rollback_image = None;
        next.work.settle(at.clone());
        next.transition(SandboxStatus::Retiring, at, None)?;
        next.hydrate_operation_lease(Some(lease));
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// The owner can restore revocation authority at any credential-bearing retirement step.
    pub fn allows_retirement_credential_recovery(&self) -> bool {
        use cma_sandbox_domain::sandbox_credential_validation::retirement_credential_route;

        retirement_credential_route(
            self.status,
            self.in_flight_operation(),
            self.credential.source.is_managed(),
        )
    }

    /// Exhausted retirements keep their deletion intent and outstanding custody.
    /// The terminal work event records the exact step and its last failure.
    pub fn retirement_retry_exhausted(&self) -> bool {
        self.status == SandboxStatus::Retiring
            && self.in_flight_operation().is_some()
            && self.work.lease.is_none()
            && self.work.ready_at == super::provision::RETIREMENT_STOPPED
    }

    pub(crate) fn retirement_can_resume(&self) -> bool {
        self.retirement_retry_exhausted()
            || (self.work.lease.is_none()
                && self
                    .work
                    .retirement_credential_recovery
                    .is_some_and(|recovery| recovery.admitted.is_none()))
    }

    pub(crate) fn resume_retirement(&mut self, at: String) -> Result<(), SandboxModelError> {
        if !self.retirement_can_resume() || self.retirement_archive_pending() {
            return Err(SandboxModelError::invalid_value("sandbox.work.retirement"));
        }
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("sandbox.revision"))?;
        self.work.retirement_credential_recovery = None;
        self.work.ready_at = at.clone();
        self.work.attempts = 0;
        self.updated_at = at;
        Ok(())
    }

    /// The store records release atomically with the retirement seal.
    pub fn retirement_released_owner_slot(&self) -> bool {
        self.status == SandboxStatus::Retiring
            && self.in_flight_operation().is_some()
            && self.lifecycle.owner_slot_released
    }

    pub fn hydrate_owner_slot_released(&mut self, released: bool) {
        self.lifecycle.owner_slot_released = released;
    }

    pub fn begin_pause(
        &mut self,
        at: String,
        notice: Option<String>,
        lease: ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        self.pause_eligibility()
            .map_err(|_| SandboxModelError::invalid_value("sandbox.pause"))?;
        self.validate_operation_successor(&lease, MajorOpKind::PauseSandbox)?;
        let mut next = self.clone();
        next.lifecycle.home_recovery = next.lifecycle.select_home_recovery()?;
        if next.lifecycle.home_recovery.is_none() {
            return Err(SandboxModelError::invalid_value("sandbox.pause.home"));
        }
        next.lifecycle.paused_notice = notice;
        next.work.settle(at.clone());
        next.transition(SandboxStatus::Pausing, at, None)?;
        next.hydrate_operation_lease(Some(lease));
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub fn begin_revive(
        &mut self,
        at: String,
        lease: ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        self.revive_eligibility()
            .map_err(|_| SandboxModelError::invalid_value("sandbox.revive"))?;
        self.validate_operation_successor(&lease, MajorOpKind::ReviveSandbox)?;
        let mut next = self.clone();
        next.lifecycle.home_recovery = next.lifecycle.select_home_recovery()?;
        if next.lifecycle.home_recovery.is_none() {
            return Err(SandboxModelError::invalid_value("sandbox.revive.home"));
        }
        next.work.settle(at.clone());
        next.transition(SandboxStatus::Reviving, at, None)?;
        next.hydrate_operation_lease(Some(lease));
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// A cancellation races physical suspension under the same lease. The
    /// store must fence dispatch and commit the rollback phase atomically.
    pub fn can_cancel_pause(&self) -> bool {
        self.status == SandboxStatus::Pausing
            && self.runtime.is_some()
            && self
                .in_flight_operation()
                .is_some_and(|lease| lease.phase == OpExecPhase::Executing)
    }

    pub fn request_pause_cancellation(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.validate()?;
        if !self.can_cancel_pause() || crate::seconds_from_rfc3339(&at).is_none() {
            return Err(SandboxModelError::invalid_value(
                "sandbox.pause_cancellation",
            ));
        }
        let mut next = self.clone();
        let lease = next
            .lifecycle
            .op_lease
            .as_mut()
            .ok_or_else(|| SandboxModelError::invalid_value("sandbox.pause_cancellation"))?;
        lease.phase = OpExecPhase::FencingRollback;
        next.work.reset_schedule(at.clone());
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(|| SandboxModelError::invalid_value("sandbox.revision"))?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// Eligibility to begin a new pause, independent of command replay.
    pub fn pause_eligibility(&self) -> Result<(), SandboxLifecycleBlocker> {
        if self.status != SandboxStatus::Active || self.runtime.is_none() {
            Err(SandboxLifecycleBlocker::NotActive)
        } else if self.lifecycle.checkpoint_capture.is_some() {
            Err(SandboxLifecycleBlocker::CheckpointInProgress)
        } else if self.credential.pending.is_some() || self.work.lease.is_some() {
            Err(SandboxLifecycleBlocker::WorkInProgress)
        } else {
            Ok(())
        }
    }

    /// Eligibility to begin a new revival, independent of command replay.
    pub fn revive_eligibility(&self) -> Result<(), SandboxLifecycleBlocker> {
        if self.status != SandboxStatus::Paused {
            Err(SandboxLifecycleBlocker::NotPaused)
        } else if self.work.lease.is_some() || self.credential.pending.is_some() {
            Err(SandboxLifecycleBlocker::WorkInProgress)
        } else {
            Ok(())
        }
    }

    pub fn begin_image_rotation(
        &mut self,
        target_runtime_version: String,
        at: String,
        lease: ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        self.validate_custom_rotation(&target_runtime_version)?;
        let invalid = || SandboxModelError::invalid_value("sandbox.image_rotation");
        if self.status != SandboxStatus::Active
            || self.lifecycle.checkpoint_capture.is_some()
            || self.credential.pending.is_some()
            || self.work.lease.is_some()
        {
            return Err(invalid());
        }
        self.validate_operation_successor(&lease, MajorOpKind::UpdateSandboxImage)?;
        let mut next = self.clone();
        next.lifecycle.home_recovery = next.lifecycle.select_home_recovery()?;
        if next.lifecycle.home_recovery.is_none() {
            return Err(invalid());
        }
        let original = self
            .runtime
            .as_ref()
            .ok_or_else(invalid)?
            .runtime_version
            .clone();
        if next.runtime_update_request_is_settled() {
            return Err(invalid());
        }
        let request = next
            .lifecycle
            .runtime_update
            .as_mut()
            .and_then(|state| state.request.as_mut())
            .filter(|request| !request.is_terminal())
            .ok_or_else(invalid)?;
        if request.target_version != target_runtime_version {
            return Err(invalid());
        }
        request.started_at = Some(at.clone());
        next.lifecycle.rollback_image = Some(original);
        next.hydrate_pending_followup_update(None)?;
        next.work.settle(at.clone());
        next.transition(SandboxStatus::Rotating, at, None)?;
        next.hydrate_operation_lease(Some(lease));
        next.validate()?;
        *self = next;
        Ok(())
    }
}
