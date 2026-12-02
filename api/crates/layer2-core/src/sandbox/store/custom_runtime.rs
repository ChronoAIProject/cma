//! Atomic operator admission for retained-home custom image migrations.
use serde::{Deserialize, Serialize};

use super::{RuntimeActivityProof, SandboxMaintenanceApplication, SandboxStoreError};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::{
    runtime_update_agents_are_idle, Agent, RuntimeBinding, RuntimeMigrationIdentity, Sandbox,
    SandboxCustomRuntimeMigration, SandboxEventKind, SandboxReviveCause, SandboxRotationIdentity,
    SandboxStatus,
};

const MAX_RETAINED_REQUEST_KEYS: usize = 128;

/// A Paused admission still checks every current child, command and session.
/// Running admission additionally carries qualified, complete quiet evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeMigrationClearance {
    Paused,
    Observed { proof: Box<RuntimeActivityProof> },
}

/// Retained in the same aggregate write that starts a manual image update. This is
/// permanent replay authority, not a reusable permission to start future work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeMigrationAdmissionBasis {
    pub authority_id: String,
    pub policy_id: String,
    pub request_key: String,
    pub identity: crate::sandbox::RuntimeMigrationIdentity,
    pub authority_issued_at_ms: i64,
    pub authority_expires_at_ms: i64,
    pub approved_target: String,
    pub source_runtime: Option<RuntimeBinding>,
    pub clearance: RuntimeMigrationClearance,
    pub admitted_at: String,
    pub previous_request_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_admissions: Vec<RuntimeMigrationAdmissionBasis>,
}

/// The service resolves this internally from qualified operator configuration.
/// HTTP accepts expected identity guards, never this authority or a quiet claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxCustomRuntimeMigrationAdmission {
    pub migration: SandboxCustomRuntimeMigration,
    pub expected_current_revision: u64,
    pub basis: RuntimeMigrationAdmissionBasis,
    pub restart_failed: bool,
}

impl SandboxCustomRuntimeMigrationAdmission {
    pub fn sandbox_id(&self) -> &crate::SandboxId {
        &self.migration.origin.sandbox_id
    }

    /// Exact read-only replay is resolved before requiring a live bundle. An
    /// explicit restart always takes a new activity admission without retargeting.
    pub fn is_replay(&self, sandbox: &Sandbox) -> Result<bool, SandboxStoreError> {
        let matched = matching_custom_runtime_replay(
            sandbox,
            &self.migration,
            &self.basis.authority_id,
            self.expected_current_revision,
            self.restart_failed,
        )?;
        if !matched {
            return Ok(false);
        }
        let basis = sandbox
            .lifecycle
            .custom_runtime
            .as_ref()
            .and_then(|state| state.admission_basis.as_ref())
            .ok_or_else(invalid)?;
        let original = std::iter::once(basis.as_ref())
            .chain(basis.earlier_admissions.iter())
            .find(|basis| {
                basis.authority_id == self.basis.authority_id
                    && basis.identity.revision == self.expected_current_revision
            })
            .ok_or_else(invalid)?;
        if original.policy_id != self.basis.policy_id
            || original.request_key != self.basis.request_key
            || original.identity != self.basis.identity
            || original.approved_target != self.basis.approved_target
            || original.source_runtime != self.basis.source_runtime
            || original.clearance != self.basis.clearance
            || original.authority_issued_at_ms != self.basis.authority_issued_at_ms
            || original.authority_expires_at_ms != self.basis.authority_expires_at_ms
        {
            return Err(SandboxStoreError::Conflict);
        }
        Ok(true)
    }
}

pub fn matching_custom_runtime_replay(
    sandbox: &Sandbox,
    request: &SandboxCustomRuntimeMigration,
    authority_id: &str,
    expected_current_revision: u64,
    restart_failed: bool,
) -> Result<bool, SandboxStoreError> {
    sandbox.validate().map_err(|_| invalid())?;
    let Some(state) = sandbox.lifecycle.custom_runtime.as_ref() else {
        return Ok(false);
    };
    let basis = state.admission_basis.as_ref().ok_or_else(invalid)?;
    if state.migration.request_key == request.request_key {
        if state.migration != *request {
            return Err(SandboxStoreError::Conflict);
        }
        // The retained bases are ordered from the original request through
        // each explicit restart. Only a recorded restart can replay as one.
        let accepted = basis
            .earlier_admissions
            .iter()
            .chain(std::iter::once(basis.as_ref()))
            .skip(usize::from(restart_failed))
            .any(|basis| {
                basis.authority_id == authority_id
                    && basis.identity.revision == expected_current_revision
            });
        if !accepted && !restart_failed {
            return Err(SandboxStoreError::Conflict);
        }
        return Ok(accepted);
    }
    if basis.previous_request_keys.contains(&request.request_key) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(false)
}

/// Plan an operator migration under the store's exact activity and write guard.
#[doc(hidden)]
pub fn apply_custom_runtime_migration(
    current: &Sandbox,
    agents: &[Agent],
    admission: &SandboxCustomRuntimeMigrationAdmission,
    issue_lease: impl FnOnce(MajorOpKind) -> Result<ActiveOpLease, SandboxStoreError>,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    if admission.is_replay(current)? {
        return Ok(SandboxMaintenanceApplication::Complete(
            super::SandboxMaintenanceOutcome::AlreadyScheduled,
        ));
    }
    let mut basis = admission.basis.clone();
    basis.validate_at(runtime_migration_now_ms()?)?;
    if current.revision != admission.expected_current_revision
        || admission.sandbox_id() != &current.id
        || basis.identity != RuntimeMigrationIdentity::capture(current)?
        || basis.request_key != admission.migration.request_key
        || basis.approved_target != admission.migration.target_image
        || !valid_label(&basis.authority_id)
        || !valid_label(&basis.policy_id)
        || crate::seconds_from_rfc3339(&basis.admitted_at).is_none()
        || current.retained_runtime_binding() != basis.source_runtime.as_ref()
        || !runtime_update_agents_are_idle(agents)
        || SandboxRotationIdentity::capture(current, agents).is_err()
    {
        return Err(SandboxStoreError::Conflict);
    }
    if matches!(basis.clearance, RuntimeMigrationClearance::Paused)
        && current.status != SandboxStatus::Paused
    {
        return Err(invalid());
    }
    let existing = current.lifecycle.custom_runtime.as_ref();
    if admission.restart_failed
        && existing.is_none_or(|state| {
            state.migration != admission.migration
                || state.completed_at.is_some()
                || current
                    .runtime_update_request()
                    .is_none_or(|request| request.failure.is_none())
        })
    {
        return Err(SandboxStoreError::Conflict);
    }
    let previous_basis = existing.and_then(|state| state.admission_basis.as_deref());
    basis.earlier_admissions.clear();
    if admission.restart_failed {
        let previous = previous_basis.ok_or_else(invalid)?;
        basis.earlier_admissions = previous.earlier_admissions.clone();
        let mut original = previous.clone();
        original.earlier_admissions.clear();
        basis.earlier_admissions.push(original);
        if basis.earlier_admissions.len() > 8 {
            return Err(invalid());
        }
    }
    basis.previous_request_keys = previous_basis
        .map(|previous| previous.previous_request_keys.clone())
        .unwrap_or_default();
    if let Some(state) = existing {
        if state.migration.request_key != admission.migration.request_key {
            basis
                .previous_request_keys
                .push(state.migration.request_key.clone());
        }
    }
    if basis.previous_request_keys.len() > MAX_RETAINED_REQUEST_KEYS
        || basis
            .previous_request_keys
            .contains(&admission.migration.request_key)
        || serde_json::to_vec(&basis).map_err(|_| invalid())?.len() > 4 * 1024 * 1024
    {
        return Err(invalid());
    }

    let mut next = current.clone();
    let target = basis.approved_target.clone();
    let at = basis.admitted_at.clone();
    if !next
        .request_custom_runtime_migration(admission.migration.clone(), &target, at.clone())
        .map_err(|_| invalid())?
    {
        return Err(invalid());
    }
    next.lifecycle
        .custom_runtime
        .as_mut()
        .ok_or_else(invalid)?
        .admission_basis = Some(Box::new(basis));
    match current.status {
        SandboxStatus::Paused => {
            let lease = issue_lease(MajorOpKind::ReviveSandbox)?;
            next.begin_revive(SandboxReviveCause::ExplicitRequest, at, lease)
                .map_err(|_| invalid())?;
            next.hydrate_pending_followup_update(Some(target))
                .map_err(|_| invalid())?;
        }
        SandboxStatus::Active => {
            let lease = issue_lease(MajorOpKind::UpdateSandboxImage)?;
            next.begin_image_rotation(target, at, lease)
                .map_err(|_| invalid())?;
        }
        _ => return Err(SandboxStoreError::Conflict),
    }
    // The request and the first numbered operation are one visible admission.
    next.revision = current.revision.checked_add(1).ok_or_else(invalid)?;
    next.validate().map_err(|_| invalid())?;
    Ok(SandboxMaintenanceApplication::Persist {
        expected_revision: current.revision,
        event: SandboxEventKind::StatusChanged {
            from: current.status,
            to: next.status,
        },
        sandbox: Box::new(next),
    })
}

pub(crate) fn valid_label(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

/// Pure scoped rotation transition, after the adapter's trusted policy and
/// complete transactional activity checks. Preserve its verified basis atomically.
pub fn apply_scoped_image_rotation(
    current: &Sandbox,
    agents: &[Agent],
    request: &super::SandboxImageRotationRequest,
    basis: &RuntimeMigrationAdmissionBasis,
    issue_lease: impl FnOnce(MajorOpKind) -> Result<ActiveOpLease, SandboxStoreError>,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    basis.validate_at(runtime_migration_now_ms()?)?;
    if basis.identity != crate::sandbox::RuntimeMigrationIdentity::capture(current)?
        || basis.approved_target != request.expected_runtime_version
        || (matches!(basis.clearance, RuntimeMigrationClearance::Paused)
            && current.status != SandboxStatus::Paused)
    {
        return Err(invalid());
    }
    let mut application = super::apply_image_rotation(current, agents, request, issue_lease)?;
    if let SandboxMaintenanceApplication::Persist { sandbox, .. } = &mut application {
        sandbox.lifecycle.runtime_migration_admission = Some(Box::new(basis.clone()));
    }
    Ok(application)
}

const fn invalid() -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction("custom runtime admission is invalid")
}

/// Real admission time; a bundle timestamp never chooses its own freshness.
pub fn runtime_migration_now_ms() -> Result<i64, SandboxStoreError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .ok_or_else(invalid)
}

impl RuntimeMigrationAdmissionBasis {
    pub fn validate_at(&self, now_ms: i64) -> Result<(), SandboxStoreError> {
        if self.authority_issued_at_ms > now_ms
            || self.authority_expires_at_ms < now_ms
            || self.authority_expires_at_ms < self.authority_issued_at_ms
            || self
                .authority_expires_at_ms
                .saturating_sub(self.authority_issued_at_ms)
                > 30_000
        {
            return Err(invalid());
        }
        if let RuntimeMigrationClearance::Observed { proof } = &self.clearance {
            proof.validate_at(now_ms)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::custom_runtime::test_support::{custom, pause, queue, request};
    use crate::sandbox::lifecycle_test_support::NOW;

    fn admission(current: &Sandbox, issued_at: i64) -> SandboxCustomRuntimeMigrationAdmission {
        let migration = request(current, 'b', "migration");
        SandboxCustomRuntimeMigrationAdmission {
            expected_current_revision: current.revision,
            basis: RuntimeMigrationAdmissionBasis {
                authority_id: "fixture-authority".into(),
                policy_id: "fixture-policy".into(),
                request_key: migration.request_key.clone(),
                identity: RuntimeMigrationIdentity::capture(current).unwrap(),
                authority_issued_at_ms: issued_at,
                authority_expires_at_ms: issued_at + 30_000,
                approved_target: migration.target_image.clone(),
                source_runtime: current.retained_runtime_binding().cloned(),
                clearance: RuntimeMigrationClearance::Paused,
                admitted_at: NOW.into(),
                previous_request_keys: Vec::new(),
                earlier_admissions: Vec::new(),
            },
            migration,
            restart_failed: false,
        }
    }

    #[test]
    fn custom_migration_replays_before_validating_live_admission() {
        let current = custom();
        let issued_at = crate::seconds_from_rfc3339(NOW).unwrap() as i64 * 1000;
        let admission = admission(&current, issued_at);
        let issue = |_| panic!("expired admission and replay must not issue a lease");
        assert!(matches!(
            apply_custom_runtime_migration(&current, &[], &admission, issue),
            Err(SandboxStoreError::InvalidTransaction(_))
        ));
        assert!(current.lifecycle.custom_runtime.is_none());
        assert!(current.operation_lease().is_none());

        let mut historical = current;
        assert_eq!(
            queue(&mut historical, 'b', "migration"),
            admission.migration
        );
        historical
            .lifecycle
            .custom_runtime
            .as_mut()
            .unwrap()
            .admission_basis = Some(Box::new(admission.basis.clone()));
        assert!(matches!(
            apply_custom_runtime_migration(&historical, &[], &admission, issue),
            Ok(SandboxMaintenanceApplication::Complete(
                super::super::SandboxMaintenanceOutcome::AlreadyScheduled
            ))
        ));
        let retry = SandboxCustomRuntimeMigrationAdmission {
            restart_failed: true,
            ..admission
        };
        assert!(matches!(
            apply_custom_runtime_migration(&historical, &[], &retry, issue),
            Err(SandboxStoreError::InvalidTransaction(_))
        ));
        assert!(historical.operation_lease().is_none());
    }

    #[test]
    fn paused_custom_migration_reserves_same_image_revival_and_exact_target() {
        let mut current = custom();
        pause(&mut current);
        let issued_at = runtime_migration_now_ms().unwrap();
        let admission = admission(&current, issued_at);
        let lease = ActiveOpLease::successor(
            current.operation_lease(),
            "fixture-revive".into(),
            MajorOpKind::ReviveSandbox,
            "fixture-member".into(),
            issued_at,
        )
        .unwrap();
        let application = apply_custom_runtime_migration(&current, &[], &admission, |kind| {
            assert_eq!(kind, MajorOpKind::ReviveSandbox);
            Ok(lease.clone())
        })
        .unwrap();
        let SandboxMaintenanceApplication::Persist {
            expected_revision,
            sandbox,
            event,
        } = application
        else {
            panic!("qualified admission must persist the first operation");
        };
        assert_eq!(expected_revision, current.revision);
        assert_eq!(sandbox.revision, current.revision + 1);
        assert_eq!(sandbox.status, SandboxStatus::Reviving);
        assert_eq!(
            event,
            SandboxEventKind::StatusChanged {
                from: SandboxStatus::Paused,
                to: SandboxStatus::Reviving,
            }
        );
        assert_eq!(sandbox.in_flight_operation(), Some(&lease));
        assert_eq!(sandbox.lifecycle.home, current.lifecycle.home);
        assert_eq!(
            sandbox.retained_runtime_binding(),
            current.retained_runtime_binding()
        );
        assert_eq!(
            sandbox.pending_followup_update(),
            Some(admission.migration.target_image.as_str())
        );
        assert!(sandbox.admitted_runtime_update_target().is_none());
        assert!(admission.is_replay(&sandbox).unwrap());
    }
}
