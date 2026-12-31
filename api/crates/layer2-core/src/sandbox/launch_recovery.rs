#[cfg(test)]
use super::{Sandbox, SandboxStatus, SandboxOrigin, SandboxWorkState, SandboxModelError, SandboxCredentialAuthority, SandboxSignInState};
#[cfg(test)]
use crate::profiles::ModelAccess;
pub use cma_sandbox_domain::sandbox::launch_recovery::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
    use crate::seconds_from_rfc3339;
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
