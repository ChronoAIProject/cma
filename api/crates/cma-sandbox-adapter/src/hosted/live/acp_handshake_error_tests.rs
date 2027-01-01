use super::*;
use crate::allocation_probe::AllocationProbe;
use crate::ingress_budget::{
    sizing, AllocationPlan, ClassBounds, IngressBudget, IngressClass, IngressOwnershipPolicy,
    IngressWorkScope,
};
use futures_util::FutureExt;

type Category = fn(String) -> AdapterError;

#[test]
fn access_revoked_survives_protected_setup_diagnostics() {
    assert_eq!(
        protected_setup_failure(AdapterError::AccessRevoked, "current_authority"),
        AdapterError::AccessRevoked,
    );
}

#[test]
fn access_revoked_remains_typed_without_diagnostic_allocation_under_pressure() {
    let plan = |bytes| AllocationPlan::checked("revocation diagnostics fixture", &[bytes]).unwrap();
    let root = IngressBudget::new(64 * 1024);
    let policy = IngressOwnershipPolicy::new(
        root.clone(),
        ClassBounds::new(root.capacity_bytes(), plan(4096), plan(4096)).unwrap(),
    )
    .unwrap();
    let scope = IngressWorkScope::new(
        policy
            .admit(IngressClass::Data, plan(sizing::shared_owner_bytes::<()>()))
            .unwrap(),
    );
    let available = policy.budget(IngressClass::Data).available_bytes();
    let pressure = policy
        .admit(IngressClass::Data, plan(available))
        .unwrap()
        .initialize(|| vec![0u8; available - 1024]);
    let mut probe = AllocationProbe::new();
    let error = scope
        .run(async {
            probe.track(|| {
                protected_setup_failure(
                    AdapterError::AccessRevoked.context("credential issuance"),
                    "current_authority",
                )
                .context("current authority")
            })
        })
        .now_or_never()
        .unwrap();
    assert_eq!(*error, AdapterError::AccessRevoked);
    assert!(!error.is_runtime_loss());
    assert_eq!(probe.allocated(), 0);
    assert_eq!(policy.budget(IngressClass::Data).available_bytes(), 0);
    drop((error, pressure, scope));
    root.assert_idle();
}

fn cases() -> Vec<(AdapterError, Category)> {
    let mut cases: Vec<_> = [
        AdapterError::PromptNotWritten as Category,
        AdapterError::InputAuthorityUnavailable,
        AdapterError::Unavailable,
        AdapterError::Rejected,
        AdapterError::OperationIdentityConflict,
        AdapterError::RuntimeLedgerHold,
        AdapterError::AtCapacity,
        AdapterError::Unsupported,
    ]
    .into_iter()
    .map(|category| (category("untrusted echoed descriptor".into()), category))
    .collect();
    cases.extend([
        (
            AdapterError::RuntimeStartupHold(crate::RuntimeStartupFailure::new(
                crate::RuntimeStartupFailureClass::Terminated,
                3,
            )),
            AdapterError::Unavailable as Category,
        ),
        (
            AdapterError::SkillUpgradeRefused(crate::AgentSkillUpgradeRefusal::Modified),
            AdapterError::Rejected as Category,
        ),
        (
            AdapterError::RuntimeContractMismatch(crate::RuntimeContractMismatch {
                image: "synthetic-image".into(),
                expected: "3".into(),
                found: Some("2".into()),
            }),
            AdapterError::Rejected as Category,
        ),
    ]);
    cases
}

#[test]
fn protected_error_formatting_preserves_redaction_and_category_under_pressure() {
    let plan = |bytes| AllocationPlan::checked("protected failure fixture", &[bytes]).unwrap();
    for pressure in [false, true] {
        for (source, category) in cases() {
            let root = IngressBudget::new(64 * 1024);
            let policy = IngressOwnershipPolicy::new(
                root.clone(),
                ClassBounds::new(root.capacity_bytes(), plan(4096), plan(4096)).unwrap(),
            )
            .unwrap();
            let scope = IngressWorkScope::new(
                policy
                    .admit(IngressClass::Data, plan(sizing::shared_owner_bytes::<()>()))
                    .unwrap(),
            );
            let mut probe = AllocationProbe::new();
            let error = scope
                .initialize_owned(|| async {
                    let _pressure = pressure.then(|| {
                        let available = policy.budget(IngressClass::Data).available_bytes();
                        policy
                            .admit(IngressClass::Data, plan(available))
                            .unwrap()
                            .initialize(|| vec![0u8; available - 1024])
                    });
                    Err::<(), _>(probe.track(|| protected_setup_failure(source, "permission_mode")))
                })
                .resolve_admitted_result(&policy, IngressClass::Data)
                .now_or_never()
                .unwrap()
                .unwrap_err();
            let expected = if pressure {
                String::new()
            } else {
                "channel tool session setup did not complete (phase: permission_mode)".into()
            };
            assert_eq!(error.as_adapter(), Some(&category(expected)));
            if pressure {
                assert_eq!(
                    probe.allocated(),
                    0,
                    "redaction refusal must allocate no text"
                );
            }
            drop((error, scope));
            assert_eq!(probe.live(), 0);
            root.assert_idle();
        }
    }
}

#[test]
fn protected_legacy_errors_keep_the_exact_phase_and_special_mapping() {
    for (error, category) in cases() {
        assert_eq!(
            protected_setup_failure(error, "session_load"),
            category("channel tool session setup did not complete (phase: session_load)".into())
        );
    }
    let guarded =
        AdapterError::NativeClaimNotReady(crate::agent_sandbox::native::NativeClaimGuardReason::Pending);
    assert_eq!(
        protected_setup_failure(guarded.clone(), "session_load"),
        guarded
    );
}

#[test]
fn protected_setup_maps_all_raw_errors_and_keeps_preserved_payloads() {
    use cma_runtime_wire::runtime_failure::capacity::{
        RuntimeCapacityFailure, RuntimeCapacityKind, RuntimeCapacityReason, RuntimeWorkloadClass,
    };

    let mut errors = Vec::from(crate::agent_sandbox::native::relay_readiness_retry::relay_other_error_examples());
    errors.extend([
        AdapterError::Unavailable("untrusted descriptor".into()),
        AdapterError::Rejected("untrusted descriptor".into()),
        AdapterError::RuntimeCapacity(RuntimeCapacityFailure {
            kind: RuntimeCapacityKind::Request,
            class: RuntimeWorkloadClass::Ordinary,
            reason: RuntimeCapacityReason::Exhausted,
        }),
    ]);
    let redacted = "channel tool session setup did not complete (phase: exact_phase)";
    for error in errors {
        let expected = match &error {
            AdapterError::AccessRevoked
            | AdapterError::StaleFence { .. }
            | AdapterError::NativeClaimNotReady(_)
            | AdapterError::RuntimeCapacity(_)
            | AdapterError::TransactionCleanupCapacityExhausted => error.clone(),
            AdapterError::InputAuthorityUnavailable(_) => AdapterError::InputAuthorityUnavailable(redacted.into()),
            AdapterError::PromptNotWritten(_) => AdapterError::PromptNotWritten(redacted.into()),
            AdapterError::Unavailable(_)
            | AdapterError::RuntimeStartupHold(_)
            | AdapterError::NativePoolDefinitionAbsent { .. } => AdapterError::Unavailable(redacted.into()),
            AdapterError::OperationIdentityConflict(_) => AdapterError::OperationIdentityConflict(redacted.into()),
            AdapterError::RuntimeLedgerHold(_) => AdapterError::RuntimeLedgerHold(redacted.into()),
            AdapterError::AtCapacity(_) => AdapterError::AtCapacity(redacted.into()),
            AdapterError::Unsupported(_) => AdapterError::Unsupported(redacted.into()),
            AdapterError::Rejected(_)
            | AdapterError::InitializeWorkspaceDiscarded(_)
            | AdapterError::SkillUpgradeRefused(_)
            | AdapterError::AdmittedSandboxSpecDrift
            | AdapterError::NativePoolBindingUidMismatch
            | AdapterError::NativePoolTargetWatermarkDrift
            | AdapterError::NativePoolTargetSuperseded
            | AdapterError::NativePoolDrainUnrecordedClaim
            | AdapterError::NativePoolDrainAttachedMember
            | AdapterError::NativePoolConfigurationDrift
            | AdapterError::DesktopStarting
            | AdapterError::DesktopFailed
            | AdapterError::RuntimeContractMismatch(_)
            | AdapterError::RuntimeTargetStartupExited(_) => AdapterError::Rejected(redacted.into()),
        };
        assert_eq!(protected_setup_failure(error, "exact_phase"), expected);
    }
    assert_eq!(
        super::unconfirmed_setup(),
        AdapterError::Rejected("existing conversation tool setup cannot be confirmed".into())
    );
}

#[test]
fn actual_handshake_settings_preserve_the_original_error() {
    let mut settings = super::HostedAgentOpenSettings {
        coordinated_ingress: false,
        retained_json: false,
        bounded_raw_output: false,
        bounded_permission_state: false,
        output_json_budget: false,
        shared_runtime_output: false,
        already_initialized_error: None,
        open_completion: None,
        context_refresh: None,
        permission_mode: None,
        retained_permission: None,
        own_credential: false,
        channel_tool: None,
        provider_tool: None,
        access_tool: None,
        recovered_prompt: None,
        recovered_context_sequence: None,
    };
    let error = AdapterError::Rejected("ACP working directory or permission mode is invalid".into());
    assert_eq!(super::validate_settings("/", &settings), Ok(()));
    assert_eq!(super::validate_settings("relative", &settings), Err(error.clone()));
    settings.permission_mode = Some(" trailing ".into());
    assert_eq!(super::validate_settings("/", &settings), Err(error.clone()));
    settings.permission_mode = Some("original".into());
    assert_eq!(super::validate_settings("/", &settings), Ok(()));
    settings.recovered_context_sequence = Some(1);
    assert_eq!(super::validate_settings("/", &settings), Err(error));
}
