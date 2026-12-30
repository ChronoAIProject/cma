//! Closed aggregate predicates for launch-driven sandbox recovery.

use crate::profiles::ModelAccess;
use crate::seconds_from_rfc3339;

use super::{
    lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase},
    Sandbox, SandboxCredentialAuthority, SandboxModelError, SandboxOrigin, SandboxSignInState,
    SandboxStatus, SandboxWorkState,
};

const MAX_LAUNCH_ID_BYTES: usize = 128;
const MAX_RUNTIME_VALUE_BYTES: usize = 512;
const MAX_FAILURE_DETAIL_BYTES: usize = 256;
const MAX_WORKER_HOLDER_BYTES: usize = 128;

impl Sandbox {
    /// Replay the launch repair transition under a store-issued provisioning lease.
    pub fn repair_service_grant_failure(
        &mut self,
        launch_id: &str,
        requested_at: String,
        lease: ActiveOpLease,
    ) -> Result<(), SandboxModelError> {
        if !self.has_exact_launch_origin(launch_id)
            || !self.service_grant_failure_is_repairable()
            || seconds_from_rfc3339(&requested_at).is_none()
        {
            return Err(invalid_launch_recovery());
        }
        self.validate_operation_successor(&lease, MajorOpKind::ProvisionSandbox)?;
        let mut next = self.clone();
        next.revision = next
            .revision
            .checked_add(1)
            .ok_or_else(invalid_launch_recovery)?;
        next.status = SandboxStatus::Provisioning;
        next.failure = None;
        next.updated_at = requested_at.clone();
        next.work.ready_at = requested_at;
        next.work.attempts = 0;
        next.work.lease = None;
        next.hydrate_operation_lease(Some(lease));
        next.validate()?;
        *self = next;
        Ok(())
    }

    pub(crate) fn service_grant_failure_is_repairable(&self) -> bool {
        self.status == SandboxStatus::Failed
            && self.failure.as_ref().is_some_and(|failure| {
                failure.class == "service_not_granted"
                    && valid_safe_text(&failure.detail, MAX_FAILURE_DETAIL_BYTES)
                    && self
                        .credential
                        .reaches
                        .iter()
                        .filter(|service| service.as_str() == failure.detail)
                        .count()
                        == 1
            })
            && self.has_unchanged_initial_lifecycle()
            && self.has_valid_retained_runtime()
            && self.has_initial_credential_state()
            && self.in_flight_operation().is_none()
            && self
                .operation_lease()
                .is_none_or(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox)
            && self.work.lease.is_none()
            && self.work.attempts == 0
            && seconds_from_rfc3339(&self.work.ready_at).is_some()
    }

    pub(crate) fn is_post_install_repair_replay(&self) -> bool {
        self.has_unchanged_initial_lifecycle()
            && self.has_valid_retained_runtime()
            && self.has_structurally_valid_work()
            && match self.status {
                SandboxStatus::Provisioning => {
                    self.in_flight_operation().is_some_and(|lease| {
                        lease.op_kind == MajorOpKind::ProvisionSandbox
                            && lease.phase == OpExecPhase::Executing
                    }) && (self.has_initial_credential_state()
                        || self.has_pending_initial_credential()
                        || self.has_delivered_initial_credential())
                }
                SandboxStatus::Active => {
                    self.in_flight_operation().is_none()
                        && self
                            .operation_lease()
                            .is_some_and(|lease| lease.op_kind == MajorOpKind::ProvisionSandbox)
                        && self.work.attempts == 0
                        && self.has_current_credential()
                }
                _ => false,
            }
    }

    pub(crate) fn has_exact_launch_origin(&self, launch_id: &str) -> bool {
        valid_launch_id(launch_id)
            && matches!(
                &self.origin,
                SandboxOrigin::Trigger { launch_id: bound }
                    if valid_launch_id(bound) && bound == launch_id
            )
    }

    pub(crate) fn has_structurally_valid_origin(&self) -> bool {
        match &self.origin {
            SandboxOrigin::Manual => true,
            SandboxOrigin::Trigger { launch_id } => valid_launch_id(launch_id),
            SandboxOrigin::Lifecycle { operation_id } => valid_launch_id(operation_id),
        }
    }

    pub(crate) fn has_structurally_valid_work(&self) -> bool {
        valid_work(&self.work)
    }

    fn has_unchanged_initial_lifecycle(&self) -> bool {
        let Some(generation) = self
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.provision_generation)
        else {
            return false;
        };
        let mut expected = self.clone();
        expected.lifecycle = Default::default();
        expected.lifecycle.runtime_generation_high_water = generation;
        expected.lifecycle.home = self.lifecycle.home.clone();
        expected.hydrate_operation_lease(self.operation_lease().cloned());
        self.lifecycle == expected.lifecycle
            && self.retired_at.is_none()
            && self.purge_after.is_none()
    }

    fn has_valid_retained_runtime(&self) -> bool {
        let Some(runtime) = &self.runtime else {
            return false;
        };
        let Some(generation) = runtime.provision_generation else {
            return false;
        };
        let Some(home) = self.lifecycle.home.as_ref() else {
            return false;
        };
        let Some(attachment) = home.attachment() else {
            return false;
        };
        generation > 0
            && generation == self.lifecycle.runtime_generation_high_water
            && runtime.boot_id.is_some()
            && runtime.valid_boot_id()
            && home.validate(&self.id).is_ok()
            && attachment.request.scope.is_some()
            && attachment.validate_for(self.id.as_str()).is_ok()
            && attachment.identity().is_ok()
            && self
                .work
                .execution
                .is_some_and(|execution| execution.validate().is_ok())
            && valid_safe_text(&runtime.runtime_id, MAX_RUNTIME_VALUE_BYTES)
            && valid_safe_text(&runtime.runtime_version, MAX_RUNTIME_VALUE_BYTES)
            && seconds_from_rfc3339(&runtime.bound_at).is_some_and(|bound| {
                seconds_from_rfc3339(&self.updated_at).is_some_and(|updated| bound <= updated)
            })
    }

    fn has_initial_credential_state(&self) -> bool {
        !self.credential.reaches.is_empty()
            && self.credential.key_generation == 0
            && !self.credential.delivered
            && self.credential.current.is_none()
            && self.credential.pending.is_none()
            && self.credential.revoke_debt.is_empty()
            && self.sign_in_matches_profile()
    }

    fn has_pending_initial_credential(&self) -> bool {
        !self.credential.reaches.is_empty()
            && self.credential.key_generation == 1
            && !self.credential.delivered
            && self.credential.current.is_none()
            && self.credential.revoke_debt.is_empty()
            && self
                .credential
                .pending
                .as_ref()
                .is_some_and(|authority| self.valid_current_authority(authority, 1))
            && self.sign_in_matches_profile()
    }

    fn has_delivered_initial_credential(&self) -> bool {
        !self.credential.reaches.is_empty()
            && self.credential.key_generation == 1
            && self.credential.delivered
            && self.credential.pending.is_none()
            && self.credential.revoke_debt.is_empty()
            && self
                .credential
                .current
                .as_ref()
                .is_some_and(|authority| self.valid_current_authority(authority, 1))
            && self.sign_in_matches_profile()
    }

    fn has_current_credential(&self) -> bool {
        !self.credential.reaches.is_empty()
            && self.credential.key_generation > 0
            && self.credential.delivered
            && self.credential.pending.is_none()
            && self.credential.revoke_debt.is_empty()
            && self.credential.current.as_ref().is_some_and(|authority| {
                self.valid_current_authority(authority, self.credential.key_generation)
            })
            && self.sign_in_matches_profile()
    }

    fn valid_current_authority(
        &self,
        authority: &SandboxCredentialAuthority,
        generation: u64,
    ) -> bool {
        authority.generation == generation
            && valid_safe_text(&authority.provider_key_id, MAX_RUNTIME_VALUE_BYTES)
            && self.credential.source.accepts(authority)
            && seconds_from_rfc3339(&authority.issued_at).is_some_and(|issued| {
                seconds_from_rfc3339(&self.updated_at).is_some_and(|updated| issued <= updated)
                    && (!self.credential.source.is_managed()
                        || seconds_from_rfc3339(&authority.expires_at)
                            .is_some_and(|expires| issued < expires))
            })
    }

    fn sign_in_matches_profile(&self) -> bool {
        matches!(
            (self.profile.content.model_access, self.credential.sign_in),
            (
                ModelAccess::ChronoaiManaged,
                SandboxSignInState::NotRequired
            ) | (
                ModelAccess::OwnCredentials,
                SandboxSignInState::Required | SandboxSignInState::Complete
            )
        )
    }
}

pub(crate) fn valid_launch_id(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= MAX_LAUNCH_ID_BYTES
        && !value.chars().any(char::is_control)
}

fn valid_work(work: &SandboxWorkState) -> bool {
    seconds_from_rfc3339(&work.ready_at).is_some()
        && work.next_fence > 0
        && work.lease.as_ref().is_none_or(|lease| {
            valid_safe_text(&lease.holder, MAX_WORKER_HOLDER_BYTES)
                && lease.fence > 0
                && lease.fence < work.next_fence
                && seconds_from_rfc3339(&lease.expires_at).is_some()
        })
}

fn valid_safe_text(value: &str, maximum_bytes: usize) -> bool {
    value.trim() == value
        && !value.is_empty()
        && value.len() <= maximum_bytes
        && !value.chars().any(char::is_control)
}

const fn invalid_launch_recovery() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.launch_recovery")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::{lifecycle_test_support::NOW, runtime_update_test_support::native};
    use crate::sandbox::{ProvisioningExecution, SandboxCredentialSource, TypedFailure};
    use crate::ServiceId;

    fn failed_grant() -> Sandbox {
        let mut sandbox = native();
        sandbox.origin = SandboxOrigin::Trigger {
            launch_id: "fixture-launch".into(),
        };
        sandbox.profile.content.service_scopes = vec![ServiceId::new("github")];
        sandbox.credential.reaches = sandbox.profile.content.service_scopes.clone();
        sandbox.credential.current = None;
        sandbox.credential.key_generation = 0;
        sandbox.credential.delivered = false;
        sandbox.status = SandboxStatus::Failed;
        sandbox.failure = Some(TypedFailure {
            class: "service_not_granted".into(),
            detail: "github".into(),
        });
        sandbox.work = SandboxWorkState::settled(NOW.into());
        sandbox.work.execution = Some(ProvisioningExecution::default());
        sandbox
    }

    #[test]
    fn launch_grant_repair_requires_exact_retained_receiver() {
        let failed = failed_grant();
        assert!(failed.service_grant_failure_is_repairable());
        let now_ms = i64::try_from(seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000;
        let lease = ActiveOpLease::successor(
            failed.operation_lease(),
            "fixture-provision-repair".into(),
            MajorOpKind::ProvisionSandbox,
            "fixture-member".into(),
            now_ms,
        )
        .unwrap();
        let mut repaired = failed.clone();
        repaired
            .repair_service_grant_failure("fixture-launch", NOW.into(), lease.clone())
            .unwrap();
        assert_eq!(repaired.status, SandboxStatus::Provisioning);
        assert_eq!(repaired.operation_lease(), Some(&lease));
        assert_eq!(repaired.runtime, failed.runtime);
        assert_eq!(repaired.lifecycle.home, failed.lifecycle.home);
        assert_eq!(repaired.work.execution, failed.work.execution);
        assert_eq!(repaired.revision, failed.revision + 1);
        assert!(repaired.is_post_install_repair_replay());

        for case in 0..6 {
            let mut corrupt = failed.clone();
            match case {
                0 => corrupt.runtime.as_mut().unwrap().boot_id = None,
                1 => corrupt.runtime.as_mut().unwrap().provision_generation = None,
                2 => corrupt.lifecycle.runtime_generation_high_water += 1,
                3 => corrupt.lifecycle.home = None,
                4 => corrupt.lifecycle.home.as_mut().unwrap().released = true,
                5 => corrupt.work.execution = None,
                _ => unreachable!(),
            }
            let before = corrupt.clone();
            assert!(
                !corrupt.service_grant_failure_is_repairable(),
                "case {case}"
            );
            assert!(corrupt
                .repair_service_grant_failure("fixture-launch", NOW.into(), lease.clone())
                .is_err());
            assert_eq!(corrupt, before);
        }
    }

    #[test]
    fn completed_launch_repair_replays_supplied_credential_authority() {
        let mut sandbox = failed_grant();
        let now_ms = i64::try_from(seconds_from_rfc3339(NOW).unwrap()).unwrap() * 1000;
        let lease = ActiveOpLease::successor(
            sandbox.operation_lease(),
            "fixture-provision-repair".into(),
            MajorOpKind::ProvisionSandbox,
            "fixture-member".into(),
            now_ms,
        )
        .unwrap();
        sandbox
            .repair_service_grant_failure("fixture-launch", NOW.into(), lease.clone())
            .unwrap();
        sandbox
            .transition(SandboxStatus::Active, NOW.into(), None)
            .unwrap();
        sandbox.credential.key_generation = 1;
        sandbox.credential.delivered = true;

        let digest = "a".repeat(64);
        let authority = SandboxCredentialAuthority {
            generation: 1,
            provider_key_id: format!("provided-{digest}"),
            provider_state_version: 1,
            issued_at: NOW.into(),
            expires_at: String::new(),
            grant_fingerprint: "b".repeat(64),
        };
        for source in [
            SandboxCredentialSource::Provided { key_sha256: digest },
            SandboxCredentialSource::Binding {
                binding_id: "fixture-binding".into(),
                tool_endpoint: None,
            },
        ] {
            sandbox.credential.source = source;
            sandbox.credential.current = Some(authority.clone());
            sandbox.validate().unwrap();
            assert_eq!(sandbox.operation_lease(), Some(&lease));
            assert!(sandbox.is_post_install_repair_replay());

            sandbox.credential.current.as_mut().unwrap().provider_key_id =
                "unrelated-authority".into();
            assert!(!sandbox.is_post_install_repair_replay());
        }

        sandbox.credential.source = SandboxCredentialSource::Managed;
        sandbox.credential.current = Some(SandboxCredentialAuthority {
            provider_key_id: "fixture-managed".into(),
            expires_at: "2026-09-06T00:00:00Z".into(),
            ..authority
        });
        sandbox.validate().unwrap();
        assert!(sandbox.is_post_install_repair_replay());

        sandbox.credential.current.as_mut().unwrap().expires_at = NOW.into();
        assert!(!sandbox.is_post_install_repair_replay());
    }
}
