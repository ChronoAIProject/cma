//! Observation deadlines never cancel execution or grant runtime readiness.
use serde::Serialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use super::{Sandbox, SandboxStatus};

mod admission;
pub use admission::SandboxLifecycleAdmission;

pub const LIFECYCLE_RESULT_SECONDS: u64 = 90;

impl super::SandboxService {
    /// Resolve only the caller's own durable commands on this authorized page.
    pub async fn inventory_command_results(
        &self,
        caller: &crate::Caller,
        sandboxes: &[&Sandbox],
    ) -> Result<
        std::collections::BTreeMap<crate::SandboxId, SandboxLifecycleResult>,
        super::SandboxServiceError,
    > {
        let commands: Vec<_> = sandboxes
            .iter()
            .copied()
            .filter(|sandbox| {
                sandbox.owner == caller.subject
                    && SandboxLifecycleAdmission::uses_command_receipt(sandbox)
            })
            .collect();
        if commands.is_empty() {
            return Ok(Default::default());
        }
        let admissions = self
            .store
            .lifecycle_result_admissions(&commands)
            .await
            .map_err(|_| {
                super::SandboxServiceError::Unavailable("lifecycle admission unavailable".into())
            })?;
        let now = SystemTime::now();
        let can_retire = caller.require(crate::Capability::DeleteOwnSandbox).is_ok();
        Ok(commands
            .into_iter()
            .filter_map(|sandbox| {
                SandboxLifecycleResult::observe_with_admission(
                    sandbox,
                    None,
                    admissions.get(&sandbox.id),
                    now,
                    can_retire,
                )
                .map(|result| (sandbox.id.clone(), result))
            })
            .collect())
    }

    /// Rotations need no additional admission reads for the owner's inventory.
    pub fn rotation_lifecycle_result(
        &self,
        caller: &crate::Caller,
        sandbox: &Sandbox,
    ) -> Option<SandboxLifecycleResult> {
        if sandbox.owner != caller.subject
            || (sandbox.status != SandboxStatus::Rotating && !runtime_update_parked(sandbox))
        {
            return None;
        }
        SandboxLifecycleResult::observe_with_admission(
            sandbox,
            None,
            None,
            SystemTime::now(),
            caller.require(crate::Capability::DeleteOwnSandbox).is_ok(),
        )
    }

    pub async fn lifecycle_result(
        &self,
        caller: &crate::Caller,
        sandbox: &Sandbox,
    ) -> Result<Option<SandboxLifecycleResult>, super::SandboxServiceError> {
        if sandbox.owner != caller.subject {
            return Ok(None);
        }
        let retirement = if sandbox.status == SandboxStatus::Retiring
            && !SandboxLifecycleAdmission::uses_command_receipt(sandbox)
        {
            self.store
                .retirement_admitted_at(&sandbox.id)
                .await
                .map_err(|_| {
                    super::SandboxServiceError::Unavailable(
                        "lifecycle admission unavailable".into(),
                    )
                })?
        } else {
            None
        };
        let admission = if sandbox.status == SandboxStatus::Failed
            || SandboxLifecycleAdmission::uses_command_receipt(sandbox)
        {
            self.store
                .lifecycle_result_admission(sandbox)
                .await
                .map_err(|_| {
                    super::SandboxServiceError::Unavailable(
                        "lifecycle admission unavailable".into(),
                    )
                })?
        } else {
            None
        };
        Ok(SandboxLifecycleResult::observe_with_admission(
            sandbox,
            retirement.as_deref(),
            admission.as_ref(),
            SystemTime::now(),
            caller.require(crate::Capability::DeleteOwnSandbox).is_ok(),
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxLifecycleResultState {
    InProgress,
    RecoverablePending,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxLifecycleAction {
    Observe,
    Retire,
}

/// Additive read projection, never persisted inside a strict aggregate reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SandboxLifecycleResult {
    pub state: SandboxLifecycleResultState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub started_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_due_at: Option<String>,
    pub continuing: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_slot_released: Option<bool>,
    pub actions: Vec<SandboxLifecycleAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_seconds: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub services: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consent_url: Option<String>,
}

impl SandboxLifecycleResult {
    pub const CREATE_ACCESS_TIMEOUT: &'static str =
        "Your permission for CMA did not arrive in time, so no Agent was created. You can start again. If NyxID says that your Sandbox place is still in use, retire the failed Sandbox first: choose Retire environment on the Sandboxes page in NyxID, or call DELETE /api/v1/sandboxes/{id} through NyxID.";

    /// `retirement_admitted_at` is the atomic Retiring event, not updated_at,
    /// retry scheduling, a worker lease or the observer's first local sighting.
    pub fn observe(
        sandbox: &Sandbox,
        retirement_admitted_at: Option<&str>,
        now: SystemTime,
        owner_can_retire: bool,
    ) -> Option<Self> {
        Self::observe_with_admission(sandbox, retirement_admitted_at, None, now, owner_can_retire)
    }

    pub fn observe_with_admission(
        sandbox: &Sandbox,
        retirement_admitted_at: Option<&str>,
        admission: Option<&SandboxLifecycleAdmission>,
        now: SystemTime,
        owner_can_retire: bool,
    ) -> Option<Self> {
        if sandbox.status == SandboxStatus::Retiring {
            let exhausted = sandbox.retirement_retry_exhausted();
            let lease = sandbox.in_flight_operation();
            let observation = if let Some(lease) = lease {
                Self::from_lease(lease, admission, now, exhausted)
            } else {
                retirement_admitted_at.and_then(|at| {
                    Self::from_admission(format!("{}:retire:{at}", sandbox.id), at, now, exhausted)
                })
            };
            let mut result = observation.unwrap_or_else(Self::unknown_failure);
            result.owner_slot_released = Some(sandbox.retirement_released_owner_slot());
            if exhausted {
                result.code = Some("retirement_retry_exhausted");
            } else if lease.is_none() && retirement_admitted_at.is_none() {
                result.state = SandboxLifecycleResultState::InProgress;
                result.code = None;
                result.continuing = true;
                result.retry_after_seconds = Some(5);
            }
            return Some(result);
        }
        let mut result = if sandbox.status == SandboxStatus::Failed {
            admission
                .and_then(|admission| {
                    Self::from_admission(
                        admission.operation_id.clone(),
                        &admission.requested_at,
                        now,
                        true,
                    )
                })
                .unwrap_or_else(Self::unknown_failure)
        } else {
            let parked = runtime_update_parked(sandbox);
            let mut result = if let Some(lease) = sandbox.in_flight_operation() {
                Self::from_lease(lease, admission, now, false)
            } else if parked {
                Self::from_lease(sandbox.operation_lease()?, None, now, true)
            } else if sandbox.status == SandboxStatus::Paused {
                let (fence, code) = sandbox.lifecycle.committed_revive_failure?;
                let lease = sandbox.operation_lease()?;
                if lease.op_fence != fence || sandbox.is_runtime_loss_revive(lease) {
                    return None;
                }
                let mut result = Self::from_lease(lease, admission, now, true)?;
                result.code = Some(code);
                if code == "service_not_allowed" {
                    if let Some((services, link)) = &sandbox.lifecycle.revive_consent {
                        result.detail = Some(format!("You have not allowed CMA to use these services: {}. Allow them and try Revive again.", services.join(", ")));
                        result.services = Some(services.clone());
                        result.consent_url = link.clone();
                    }
                } else if code == "sandbox_revive_access_timeout" {
                    result.detail=Some("Your permission for CMA did not arrive in time. Your Sandbox is still paused. You can try Revive again.".into());
                }
                Some(result)
            } else if sandbox.status == SandboxStatus::Provisioning {
                Self::from_admission(
                    format!("{}:create:{}", sandbox.id, sandbox.created_at),
                    &sandbox.created_at,
                    now,
                    false,
                )
            } else {
                None
            }?;
            if parked {
                result.code = Some("runtime_update_parked");
            } else if result.state == SandboxLifecycleResultState::RecoverablePending
                && stalled_runtime_rotation(sandbox)
            {
                result.code = Some("runtime_update_stalled");
            }
            result
        };
        if sandbox.status == SandboxStatus::Failed
            && sandbox
                .failure
                .as_ref()
                .is_some_and(|failure| failure.class == "sandbox_create_access_timeout")
        {
            result.code = Some("sandbox_create_access_timeout");
            result.detail = Some(Self::CREATE_ACCESS_TIMEOUT.into());
        }
        if owner_can_retire
            && retirement_admissible(sandbox)
            && !matches!(
                sandbox.status,
                SandboxStatus::Retiring | SandboxStatus::Retired
            )
        {
            result.actions.push(SandboxLifecycleAction::Retire);
        }
        Some(result)
    }

    fn unknown_failure() -> Self {
        Self {
            state: SandboxLifecycleResultState::Failed,
            code: Some("lifecycle_failed_admission_unavailable"),
            operation_id: None,
            started_at: None,
            result_due_at: None,
            continuing: false,
            owner_slot_released: None,
            actions: vec![SandboxLifecycleAction::Observe],
            detail: None,
            services: None,
            consent_url: None,
            retry_after_seconds: None,
        }
    }

    /// A queued control is recoverable by observing its original receipt. It
    /// grants no additional resource authority or runtime readiness.
    pub fn queued_control(
        record: &super::control::SandboxControlRecord,
        now: SystemTime,
    ) -> Option<Self> {
        if !record.queued() || record.validate().is_err() {
            return None;
        }
        Self::from_admission(
            record.envelope.command_id.to_string(),
            &record.admitted_at,
            now,
            false,
        )
    }

    fn from_admission(
        operation_id: String,
        started_at: &str,
        now: SystemTime,
        failed: bool,
    ) -> Option<Self> {
        let due = crate::seconds_from_rfc3339(started_at)?.checked_add(LIFECYCLE_RESULT_SECONDS)?;
        let overdue = now.duration_since(UNIX_EPOCH).ok()?.as_secs() >= due;
        let state = if failed {
            SandboxLifecycleResultState::Failed
        } else if overdue {
            SandboxLifecycleResultState::RecoverablePending
        } else {
            SandboxLifecycleResultState::InProgress
        };
        Some(Self {
            state,
            code: if failed {
                Some("lifecycle_failed")
            } else if overdue {
                Some("lifecycle_wait_exceeded")
            } else {
                None
            },
            operation_id: Some(operation_id),
            started_at: Some(started_at.into()),
            result_due_at: Some(crate::rfc3339_at(UNIX_EPOCH + Duration::from_secs(due))),
            continuing: !failed,
            owner_slot_released: None,
            actions: vec![SandboxLifecycleAction::Observe],
            detail: None,
            services: None,
            consent_url: None,
            retry_after_seconds: (!failed).then_some(5),
        })
    }

    fn from_lease(
        lease: &ActiveOpLease,
        admission: Option<&SandboxLifecycleAdmission>,
        now: SystemTime,
        failed: bool,
    ) -> Option<Self> {
        if let Some(proof) = admission.filter(|proof| proof.operation_id == lease.op_id) {
            return Self::from_admission(lease.op_id.clone(), &proof.requested_at, now, failed);
        }
        // Takeover preserves the original hard deadline. Lease expiry only
        // measures how long the current worker holds custody.
        let started_at = crate::rfc3339_at(UNIX_EPOCH.checked_add(lease_started_at(lease)?)?);
        Self::from_admission(lease.op_id.clone(), &started_at, now, failed)
    }
}

// Use the same model and successor checks as owner DELETE and its commit.
// Corrupt/held snapshots must not promise a destructive action.
fn retirement_admissible(sandbox: &Sandbox) -> bool {
    let Some(at_ms) = crate::seconds_from_rfc3339(&sandbox.updated_at)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| seconds.checked_mul(1_000))
    else {
        return false;
    };
    let probe_id = format!("{}:retire-observation:{}", sandbox.id, sandbox.revision);
    let Some(lease) = ActiveOpLease::successor(
        sandbox.operation_lease(),
        probe_id,
        MajorOpKind::RetireSandbox,
        "observer".into(),
        at_ms,
    ) else {
        return false;
    };
    let mut next = sandbox.clone();
    sandbox.validate().is_ok()
        && next
            .begin_retirement(sandbox.updated_at.clone(), lease)
            .is_ok()
        && sandbox.validate_retirement_archive_successor(&next).is_ok()
}

fn stalled_runtime_rotation(sandbox: &Sandbox) -> bool {
    sandbox.status == SandboxStatus::Rotating
        && sandbox
            .in_flight_operation()
            .is_some_and(|lease| lease.phase == OpExecPhase::FencingRollback)
}

pub fn runtime_update_parked(sandbox: &Sandbox) -> bool {
    let Some(request) = sandbox.runtime_update_request() else {
        return false;
    };
    let Some(lease) = sandbox.operation_lease() else {
        return false;
    };
    // A failed update becomes a settled result after the original runtime returns
    // to Active or after the rollback worker confirms absence and publishes Paused.
    matches!(
        sandbox.status,
        SandboxStatus::Active | SandboxStatus::Paused
    ) && lease.op_kind == MajorOpKind::UpdateSandboxImage
        && lease.phase == OpExecPhase::FencingRollback
        && request.completed_at.is_none()
        && request.failure.is_some()
        && request
            .started_at
            .as_deref()
            .and_then(crate::seconds_from_rfc3339)
            .zip(lease_started_at(lease))
            .is_some_and(|(started, admitted)| started == admitted.as_secs())
}

fn lease_started_at(lease: &ActiveOpLease) -> Option<Duration> {
    let budget_ms = i64::try_from(lease.op_kind.hard_deadline().as_millis()).ok()?;
    let admitted_ms = u64::try_from(lease.deadline_at_ms.checked_sub(budget_ms)?).ok()?;
    Some(Duration::from_millis(admitted_ms))
}

#[cfg(test)]
mod tests;
