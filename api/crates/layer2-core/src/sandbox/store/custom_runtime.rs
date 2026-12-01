//! Atomic operator admission for retained-home custom image migrations.
use serde::{Deserialize, Serialize};

use super::{RuntimeActivityProof, SandboxMaintenanceApplication, SandboxStoreError};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use crate::sandbox::{
    Agent, RuntimeBinding, Sandbox, SandboxCustomRuntimeMigration, SandboxEventKind, SandboxStatus,
};

/// A Paused admission still checks every current child, command and session.
/// Running admission additionally carries qualified, complete quiet evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RuntimeMigrationClearance {
    Paused,
    Observed { proof: Box<RuntimeActivityProof> },
}

/// Retained in the same aggregate write that starts ImageRotation. This is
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
        if restart_failed {
            return Ok(false);
        }
        let accepted = std::iter::once(basis.as_ref())
            .chain(basis.earlier_admissions.iter())
            .any(|basis| {
                basis.authority_id == authority_id
                    && basis.identity.revision == expected_current_revision
            });
        if !accepted {
            return Err(SandboxStoreError::Conflict);
        }
        return Ok(true);
    }
    if basis.previous_request_keys.contains(&request.request_key) {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(false)
}

/// Resolve an existing operator migration receipt. New image updates require
/// guarded admission so an accepted request always has a persisted operation.
#[doc(hidden)]
pub fn apply_custom_runtime_migration(
    current: &Sandbox,
    _agents: &[Agent],
    admission: &SandboxCustomRuntimeMigrationAdmission,
) -> Result<SandboxMaintenanceApplication, SandboxStoreError> {
    if admission.is_replay(current)? {
        return Ok(SandboxMaintenanceApplication::Complete(
            super::SandboxMaintenanceOutcome::AlreadyScheduled,
        ));
    }
    Err(SandboxStoreError::Unavailable(
        "guarded custom runtime migration admission is unavailable".into(),
    ))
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
    use crate::sandbox::custom_runtime::test_support::{custom, queue, request};
    use crate::sandbox::lifecycle_test_support::NOW;
    use crate::sandbox::RuntimeMigrationIdentity;

    #[test]
    fn custom_migration_preserves_exact_replay_without_starting_legacy_rotation() {
        let current = custom();
        let migration = request(&current, 'b', "migration");
        let issued_at = crate::seconds_from_rfc3339(NOW).unwrap() as i64 * 1000;
        let admission = SandboxCustomRuntimeMigrationAdmission {
            expected_current_revision: current.revision,
            basis: RuntimeMigrationAdmissionBasis {
                authority_id: "fixture-authority".into(),
                policy_id: "fixture-policy".into(),
                request_key: migration.request_key.clone(),
                identity: RuntimeMigrationIdentity::capture(&current).unwrap(),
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
        };
        assert!(matches!(
            apply_custom_runtime_migration(&current, &[], &admission),
            Err(SandboxStoreError::Unavailable(_))
        ));
        assert!(current.lifecycle.custom_runtime.is_none());
        assert!(current.lifecycle.operation.is_none());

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
            apply_custom_runtime_migration(&historical, &[], &admission),
            Ok(SandboxMaintenanceApplication::Complete(
                super::super::SandboxMaintenanceOutcome::AlreadyScheduled
            ))
        ));
        let retry = SandboxCustomRuntimeMigrationAdmission {
            restart_failed: true,
            ..admission
        };
        assert!(matches!(
            apply_custom_runtime_migration(&historical, &[], &retry),
            Err(SandboxStoreError::Unavailable(_))
        ));
        assert!(historical.lifecycle.operation.is_none());
    }
}
