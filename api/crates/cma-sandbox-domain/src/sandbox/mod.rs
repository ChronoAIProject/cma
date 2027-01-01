use serde::{Deserialize, Serialize};

use crate::profiles::SandboxProfileSnapshot;
use cma_types::{SandboxId, SubjectId};

use crate::credential::SandboxCredentialState;
use crate::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::lifecycle_metadata::SandboxLifecycleMetadata;
use crate::provision::SandboxWorkState;
use crate::sandbox_origin::SandboxOrigin;
use crate::status::SandboxStatus;
use crate::SandboxModelError;

pub use crate::runtime_binding::RuntimeBinding;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxLimits {
    pub max_workspaces: u8,
    pub max_agents_per_workspace: u8,
}

pub use crate::typed_failure::TypedFailure;

pub use crate::lifecycle_blocker::SandboxLifecycleBlocker;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct Sandbox<Request> {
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
    pub lifecycle: SandboxLifecycleMetadata<Request>,
    pub last_activity_at: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retired_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purge_after: Option<String>,
    pub revision: u64,
}

impl<Request: ProviderRequest> Sandbox<Request> {
    /// Read the stored operation identity and fence, including after settlement.
    // formal: no decision — Borrow the recorded lease.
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
    // formal: core — Retain the stored lease only when its operation owns work in the current status. | sandbox_operation::operation_owns_work
    pub fn in_flight_operation(&self) -> Option<&ActiveOpLease> {
        let lease = self.operation_lease()?;
        crate::sandbox_operation::operation_owns_work(self.status, lease.op_kind).then_some(lease)
    }

    /// Check the exact next fence and the original execution deadline.
    pub fn validate_operation_successor(
        &self,
        lease: &ActiveOpLease,
        kind: MajorOpKind,
    ) -> Result<(), SandboxModelError> {
        // Admission uses the store clock and a fresh five-second lease. This
        // reconstructs the successor without changing its original deadline.
        let lease_ms = i64::try_from(ActiveOpLease::LEASE_DURATION.as_millis())
            .expect("the fixed lease duration fits in i64");
        let admitted_at = lease.lease_until_ms.checked_sub(lease_ms);
        let expected = admitted_at.filter(|time| *time >= 0).and_then(|time| {
            ActiveOpLease::successor(
                self.operation_lease(),
                lease.op_id.clone(),
                kind,
                lease.owner_member.clone(),
                time,
            )
        });
        if expected.as_ref() != Some(lease) {
            return Err(SandboxModelError::invalid_value("sandbox.operation_lease"));
        }
        Ok(())
    }

    /// The pinned image to apply after the current same-image revival.
    pub fn pending_followup_update(&self) -> Option<&str> {
        self.lifecycle
            .pending_followup_update
            .as_ref()
            .map(crate::lifecycle::PendingFollowupUpdate::as_str)
    }

    /// Load the follow-up pin from the verified lifecycle metadata for this Sandbox.
    pub fn hydrate_pending_followup_update(
        &mut self,
        stored: Option<String>,
    ) -> Result<(), SandboxModelError> {
        self.lifecycle.pending_followup_update = stored
            .map(crate::lifecycle::PendingFollowupUpdate::try_from)
            .transpose()?;
        Ok(())
    }

    pub fn validate(&self) -> Result<(), SandboxModelError> {
        if let Some(execution) = self.work.execution {
            execution.validate()?;
        }
        if self.name.trim().is_empty() || self.name.len() > 64 {
            return Err(SandboxModelError::invalid_value("sandbox.name"));
        }
        if !(1..=16).contains(&self.limits.max_workspaces)
            || !(1..=16).contains(&self.limits.max_agents_per_workspace)
        {
            return Err(SandboxModelError::invalid_value("sandbox.limits"));
        }
        if self.revision == 0 {
            return Err(SandboxModelError::invalid_value("sandbox.revision"));
        }
        if (self.status == SandboxStatus::Failed) != self.failure.is_some() {
            return Err(SandboxModelError::invalid_value("sandbox.failure"));
        }
        if self
            .work
            .retirement_credential_recovery
            .is_some_and(|recovery| {
                !self.allows_retirement_credential_recovery()
                    || recovery
                        .admitted
                        .is_some_and(|version| !recovery.admits(version))
            })
        {
            return Err(SandboxModelError::invalid_value(
                "sandbox.work.retirement_credential_recovery",
            ));
        }
        if !self.credential.validate()
            || self.work.next_fence == 0
            || self
                .work
                .prepared_installation_digest
                .as_ref()
                .is_some_and(|digest| !crate::binding::validation::valid_sha256(digest))
        {
            return Err(SandboxModelError::invalid_value(
                "sandbox.credential_or_work",
            ));
        }
        self.validate_service_access()?;
        self.lifecycle.validate(self)?;
        self.validate_runtime_generation()?;
        self.validate_checkpoint_capture()?;
        if self.status == SandboxStatus::Paused && self.runtime.is_some() {
            return Err(SandboxModelError::invalid_value("sandbox.runtime"));
        }
        if (self.status == SandboxStatus::Retired) != self.retired_at.is_some() {
            return Err(SandboxModelError::invalid_value("sandbox.retired_at"));
        }
        if self.purge_after.is_some() && self.retired_at.is_none() {
            return Err(SandboxModelError::invalid_value("sandbox.purge_after"));
        }
        Ok(())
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
        use crate::lifecycle::{classify_request, AdmissionDecision, AdmissionRequest, AdmissionState};

        if self.status == SandboxStatus::Retiring && self.in_flight_operation() == Some(&lease) {
            return self.validate();
        }
        if !matches!(
            classify_request(AdmissionState::new(self.status), AdmissionRequest::Retire),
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
        self.status == SandboxStatus::Retiring
            && self.in_flight_operation().is_some()
            && self.credential.source.is_managed()
    }

    /// Exhausted retirements keep their deletion intent and outstanding custody.
    /// The terminal work event records the exact step and its last failure.
    pub fn retirement_retry_exhausted(&self) -> bool {
        self.status == SandboxStatus::Retiring
            && self.in_flight_operation().is_some()
            && self.work.lease.is_none()
            && self.work.ready_at == crate::provision::RETIREMENT_STOPPED
    }

    pub fn retirement_can_resume(&self) -> bool {
        self.retirement_retry_exhausted()
            || (self.work.lease.is_none()
                && self
                    .work
                    .retirement_credential_recovery
                    .is_some_and(|recovery| recovery.admitted.is_none()))
    }

    pub fn resume_retirement(&mut self, at: String) -> Result<(), SandboxModelError> {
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
    // formal: core — Use the exact stored operation, runtime presence and Sandbox status. | sandbox::lifecycle_eligibility::pause_cancellation_eligible
    pub fn can_cancel_pause(&self) -> bool {
        lifecycle_eligibility::pause_cancellation_eligible(
            self.status,
            self.runtime.is_some(),
            self.operation_lease(),
        )
    }

    // formal: core — Apply the checked rollback phase and next revision to a candidate, validate it, then publish. | sandbox::lifecycle_eligibility::plan_pause_cancellation
    pub fn request_pause_cancellation(&mut self, at: String) -> Result<(), SandboxModelError> {
        self.validate()?;
        let plan = lifecycle_eligibility::plan_pause_cancellation(
            self.status,
            self.runtime.is_some(),
            self.operation_lease(),
            &at,
            self.revision,
        )?;
        let mut next = self.clone();
        let lease = next
            .lifecycle
            .op_lease
            .as_mut()
            .ok_or_else(|| SandboxModelError::invalid_value("sandbox.pause_cancellation"))?;
        lease.phase = plan.phase;
        next.work.reset_schedule(at.clone());
        next.revision = plan
            .revision
            .ok_or_else(|| SandboxModelError::invalid_value("sandbox.revision"))?;
        next.updated_at = at;
        next.validate()?;
        *self = next;
        Ok(())
    }

    /// Eligibility to begin a new pause, independent of command replay.
    // formal: core — Pass the actual runtime, checkpoint, credential and work lease presence. | sandbox::lifecycle_eligibility::check_pause_eligibility
    pub fn pause_eligibility(&self) -> Result<(), SandboxLifecycleBlocker> {
        lifecycle_eligibility::check_pause_eligibility(
            self.status,
            self.runtime.is_some(),
            self.lifecycle.checkpoint_capture.is_some(),
            self.credential.pending.is_some(),
            self.work.lease.is_some(),
        )
    }

    /// Eligibility to begin a new revival, independent of command replay.
    // formal: core — Pass the actual status, work lease and pending credential. | sandbox::lifecycle_eligibility::check_revive_eligibility
    pub fn revive_eligibility(&self) -> Result<(), SandboxLifecycleBlocker> {
        lifecycle_eligibility::check_revive_eligibility(
            self.status,
            self.work.lease.is_some(),
            self.credential.pending.is_some(),
        )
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

pub trait ProviderRequest:
    cma_sandbox_contract::home_snapshot_job::HomeSnapshotJobPolicy
    + cma_sandbox_contract::native_pool::CleanupRequest
    + Clone
{
}
impl<T> ProviderRequest for T where
    T: cma_sandbox_contract::home_snapshot_job::HomeSnapshotJobPolicy
        + cma_sandbox_contract::native_pool::CleanupRequest
        + Clone
{
}

pub mod background_checkpoint;
pub mod checkpoint_capture;
pub mod creation_admission;
pub mod workspace_admission;
pub mod custom_runtime;
pub mod failed_provision;
pub mod home_recovery;
pub mod hierarchy_records;
pub mod hierarchy_selection;
mod ledger_retirement;
pub mod home_restore;
pub mod launch_recovery;
pub mod ledger_collection_artifact;
pub mod agent_bootstrap;
pub mod lifecycle_bootstrap;
pub mod lifecycle_eligibility;
pub mod lifecycle_execution;
pub mod lifecycle_execution_support;
pub mod lifecycle_service_access;
pub mod managed_reopen;
pub mod restored_connection;
pub mod retained_runtime_transition;
pub mod retirement_archive;
pub mod runtime_generation;
pub mod runtime_health;
pub mod runtime_image_origin;
pub mod runtime_recovery;
pub mod runtime_update;
pub mod runtime_update_resume;
pub mod service_access;
pub mod service_admission;
pub mod service_scope;
mod source_ports;
pub mod stop_retirement_work;
pub mod store;
pub mod suspended_runtime;
pub mod unpublished_recovery;
pub mod unpublished_recovery_legacy;
pub mod unpublished_recovery_state;
pub mod unpublished_recovery_transition;
pub mod workspace_offline;

use self::retained_runtime_transition::next_replacement_runtime_generation;
use self::runtime_update::runtime_update_agents_are_idle;
use crate::agent::Agent;
use crate::checkpoint::{SandboxCheckpointPublication, SandboxCheckpointRef};
use crate::credential::{
    SandboxCredentialAuthority, SandboxServiceGrant, SandboxServiceScopeRevision,
    SandboxSignInState,
};
use crate::home::SandboxHome;
use crate::home_recovery_records::SandboxRecoveryPause;
use crate::interruption::{SandboxInterruption, SandboxInterruptionCause};
use crate::lifecycle;
use crate::lifecycle_metadata::LifecycleMetadataSource;
use crate::retained_runtime_records::{
    RetainedRuntimePolicyBinding, RetainedRuntimeTransition, RetainedRuntimeTransitionRequest,
};
use crate::revive::{SandboxReviveCause, SandboxReviveFailureClass};
use crate::rotation_records::SandboxRotationIdentity;
use crate::rotation_records::{SandboxRotationSource, SandboxRotationSourceView};
use crate::runtime_update_records::{SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState};
use crate::sandbox_event::SandboxEventKind;
use crate::status::AgentStatus;
use crate::unpublished_recovery_records::{
    SandboxUnpublishedRecoveryProof, SandboxUnpublishedRecoveryState,
};
use crate::workspace::Workspace;
