use cma_runtime_wire::{agent_skill_install, runtime_failure, wire::v4};
use cma_sandbox_contract::error::{
    AgentSkillUpgradeRefusal, InitializeWorkspaceFailureEvidence, NativeClaimGuardReason,
    RuntimeCapacityReason, RuntimeContractMismatch, RuntimeStartupFailureClass,
    RuntimeTargetStartupExit,
};
use std::fmt::{self, Write};

#[test]
fn error_evidence_keeps_wire_type_identity() {
    let claim: NativeClaimGuardReason = runtime_failure::NativeClaimGuardReason::Pending;
    let capacity: RuntimeCapacityReason = runtime_failure::RuntimeCapacityReason::QueueFull;
    let mismatch: RuntimeContractMismatch = runtime_failure::RuntimeContractMismatch {
        image: "fixture-image".into(),
        expected: "4".into(),
        found: None,
    };
    assert_eq!(claim, NativeClaimGuardReason::Pending);
    assert_eq!(capacity, RuntimeCapacityReason::QueueFull);
    assert_eq!(mismatch.found, None);
}

#[test]
fn startup_class_keeps_its_literal_tag_and_formatter_behavior() {
    use RuntimeStartupFailureClass::*;
    const LABELS: [&str; 3] = [
        ExitedBeforeServing.as_str(),
        OutOfMemory.as_str(),
        Terminated.as_str(),
    ];
    let cases = [
        (
            ExitedBeforeServing,
            "exited_before_serving",
            "ExitedBeforeServing",
        ),
        (OutOfMemory, "out_of_memory", "OutOfMemory"),
        (Terminated, "terminated", "Terminated"),
    ];
    for (index, &(class, label, debug)) in cases.iter().enumerate() {
        assert_eq!(class as usize, index);
        assert_eq!(LABELS[index], label);
        assert_eq!(class.as_str(), label);
        assert_eq!(format!("{class:?}"), debug);
        assert_eq!(class.to_string(), label);
        assert_eq!(format!("{class:>30.2}"), label);
        for (other_index, &(other, _, _)) in cases.iter().enumerate() {
            assert_eq!(class == other, index == other_index);
        }

        let mut writer = RefusingLabelWriter { seen: None };
        assert_eq!(write!(&mut writer, "{class}"), Err(fmt::Error));
        assert_eq!(writer.seen.as_deref(), Some(label));
    }
}

#[test]
fn startup_failure_preserves_the_supplied_probe_and_diagnostic() {
    use cma_runtime_wire::runtime::RuntimeHandle;
    use cma_sandbox_contract::error::{RuntimeStartupFailure, RuntimeStartupProbe};

    let failure = RuntimeStartupFailure::new(RuntimeStartupFailureClass::OutOfMemory, 3);
    assert!(failure.probe().is_none());
    let probe = RuntimeStartupProbe {
        runtime: RuntimeHandle("fixture-runtime".into()),
        sandbox_id: "fixture-sandbox".into(),
        generation: 4,
        next_probe_at: tokio::time::Instant::now(),
    };
    let failure = failure.with_probe(probe.clone());
    assert_eq!(failure.probe(), Some(&probe));
    assert_eq!(failure.to_string(), "out_of_memory; consecutive=3");
    assert_eq!(format!("{probe:?}"), "RuntimeStartupProbe { .. }");
    assert_eq!(RuntimeStartupFailure::START_LIMIT, 3);
}

struct RefusingLabelWriter {
    seen: Option<String>,
}

impl Write for RefusingLabelWriter {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        if value.is_empty() {
            return Ok(());
        }
        assert!(self.seen.is_none());
        self.seen = Some(value.to_owned());
        Err(fmt::Error)
    }
}

#[test]
fn target_startup_exit_keeps_exact_display() {
    let exit = RuntimeTargetStartupExit {
        sandbox_uid: "fixture-sandbox".into(),
        pod_uid: "fixture-pod".into(),
        generation: 4,
        target_image: "fixture-image".into(),
        container_id: "fixture-container".into(),
        exit_code: 17,
        reason: Some("fixture terminal reason".into()),
    };
    assert_eq!(
        exit.to_string(),
        "target runtime container exited with code 17 before ready (sandbox_uid=fixture-sandbox, pod_uid=fixture-pod, generation=4)"
    );
}

#[test]
fn existing_wire_refusals_keep_concrete_types_and_encoding() {
    use agent_skill_install::AgentSkillUpgradeRefusal::*;
    let cases: [(AgentSkillUpgradeRefusal, &str, &str); 5] = [
        (
            Modified,
            "agent_skill_upgrade_modified",
            "Save edits outside the skill directory and restore the installed archive's files before retrying.",
        ),
        (
            PreviousUnavailable,
            "agent_skill_upgrade_previous_unavailable",
            "Restore access to the exact previous archive or its checksum-verified warm cache before retrying.",
        ),
        (
            RetentionFull,
            "agent_skill_upgrade_retention_full",
            "Ask an infrastructure operator to archive settled retained skill trees; CMA has no retention cleanup endpoint. Preserve pending evidence, then retry.",
        ),
        (
            RecoveryConflict,
            "agent_skill_upgrade_recovery_conflict",
            "The previous version remains effective. Preserve the staged trees; save and restore local skill edits, then retry with a new key.",
        ),
        (
            PreparationExhausted,
            "agent_skill_upgrade_preparation_exhausted",
            "The previous version remains effective. Preparation failed five times; restore the archive or runtime dependency, then retry with a new key.",
        ),
    ];
    for (refusal, code, diagnostic) in cases {
        assert_eq!(refusal.code(), code);
        assert_eq!(refusal.to_string(), diagnostic);
    }

    let evidence: InitializeWorkspaceFailureEvidence = v4::InitializeWorkspaceFailureEvidence {
        rt_op_id: "fixture-operation".into(),
        workspace_id: "fixture-workspace".into(),
        name: "checkout".into(),
        authority_fence: 7,
        reason: "staging discarded".into(),
    };
    let response = v4::InitializeWorkspaceFailureResponse::Discarded(evidence);
    let json = concat!(
        r#"{"code":"workspace_initialize_discarded","rt_op_id":"fixture-operation","#,
        r#""workspace_id":"fixture-workspace","name":"checkout","authority_fence":7,"#,
        r#""reason":"staging discarded"}"#,
    );
    assert_eq!(serde_json::to_string(&response).unwrap(), json);
    assert_eq!(
        serde_json::from_str::<v4::InitializeWorkspaceFailureResponse>(json).unwrap(),
        response
    );
    assert_eq!(v4::INITIALIZE_WORKSPACE_DISCARDED_STATUS.as_u16(), 422);
    let mut extra: serde_json::Value = serde_json::from_str(json).unwrap();
    extra["extra"] = 0.into();
    assert!(serde_json::from_value::<v4::InitializeWorkspaceFailureResponse>(extra).is_err());
}

#[tokio::test]
async fn scoped_adapter_error_preserves_the_existing_failure_on_format_refusal() {
    use cma_sandbox_contract::{
        error::AdapterError,
        ingress_budget::{AllocationPlan, ClassBounds, IngressBudget, IngressClass,
            IngressOwnershipPolicy, IngressWorkScope},
    };

    let root = IngressBudget::new(1024 * 1024);
    let floor = AllocationPlan::checked("diagnostic fixture floor", &[64 * 1024]).unwrap();
    let policy = IngressOwnershipPolicy::new(
        root.clone(),
        ClassBounds::new(root.capacity_bytes(), floor, floor).unwrap(),
    )
    .unwrap();
    let scope = || {
        IngressWorkScope::new(
            policy.admit(IngressClass::Data, floor).unwrap(),
        )
    };
    let outer = scope();
    let inner = scope();
    let oversized = "x".repeat(root.capacity_bytes());
    let error = AdapterError::Unavailable("original".into());
    assert_eq!(
        error.clone().context("detail"),
        AdapterError::Unavailable("detail: original".into())
    );

    outer.initialize_owned(|| async {
        assert_eq!(error.clone().context(&oversized), error);
        assert_eq!(
            AdapterError::unexpected_reply(&oversized),
            AdapterError::Rejected(String::new())
        );
        inner.initialize_owned(|| async {
            assert_eq!(
                AdapterError::unexpected_reply("inspect"),
                AdapterError::Rejected(
                    "runtime returned a reply for a different operation while handling inspect".into()
                )
            );
            true
        }).resolve_diagnostic_bool(&policy, IngressClass::Data).await.unwrap();
        assert_eq!(error.clone().context(&oversized), error);
        true
    }).resolve_diagnostic_bool(&policy, IngressClass::Data).await.unwrap();

    assert_eq!(
        error.context("after"),
        AdapterError::Unavailable("after: original".into())
    );
}

#[test]
fn adapter_failure_classifications_use_exact_error_variants_and_text() {
    use cma_sandbox_contract::error::{AdapterError, RuntimeStartupFailure, RuntimeStartupFailureClass};

    let exact = AdapterError::NATIVE_HOME_IDENTITY_REFUSAL;
    assert!(AdapterError::Rejected(exact.into()).is_native_home_identity_refusal());
    assert!(!AdapterError::Unavailable(exact.into()).is_native_home_identity_refusal());
    assert!(!AdapterError::Rejected(format!("{exact} ")).is_native_home_identity_refusal());

    assert!(
        AdapterError::NativePoolDefinitionAbsent { pool: false, template: true }
            .is_native_pool_binding_hold()
    );
    assert!(AdapterError::NativePoolConfigurationDrift.is_native_pool_binding_hold());
    assert!(!AdapterError::NativePoolBindingUidMismatch.is_native_pool_binding_hold());

    assert!(AdapterError::Unavailable("runtime lost".into()).is_runtime_loss());
    assert!(AdapterError::RuntimeStartupHold(RuntimeStartupFailure::new(
        RuntimeStartupFailureClass::Terminated,
        3,
    )).is_runtime_loss());
    assert!(!AdapterError::Rejected("runtime lost".into()).is_runtime_loss());
    assert_eq!(
        AdapterError::AtCapacity("original".into()).context("observed"),
        AdapterError::AtCapacity("observed: original".into()),
    );
    assert_eq!(AdapterError::AccessRevoked.context("observed"), AdapterError::AccessRevoked);
    assert_eq!(
        AdapterError::from(cma_runtime_wire::runtime_failure::WireValueError::Unavailable("wire".into())),
        AdapterError::Unavailable("wire".into()),
    );
    assert_eq!(
        AdapterError::from(cma_runtime_wire::runtime_failure::WireValueError::Rejected("wire".into())),
        AdapterError::Rejected("wire".into()),
    );
}

#[test]
fn conflict_reports_only_the_exact_decoded_fence() {
    use cma_sandbox_contract::error::{stale_fence_from_conflict, AdapterError};
    use http::StatusCode;

    let fence = br#"{"code":"stale_fence","current_fence":29}"#;
    assert_eq!(
        AdapterError::from_v4_conflict(StatusCode::CONFLICT, fence),
        Some(AdapterError::StaleFence { current_fence: 29 }),
    );
    assert_eq!(
        AdapterError::from_v4_conflict(StatusCode::UNPROCESSABLE_ENTITY, fence),
        None,
    );
    assert_eq!(
        AdapterError::from_v4_conflict(StatusCode::CONFLICT, b"invalid JSON"),
        None,
    );

    let not_read = stale_fence_from_conflict(StatusCode::UNPROCESSABLE_ENTITY.as_u16(), || {
        panic!("the non-conflict body must stay unread")
    });
    assert_eq!(not_read, None);
}

#[test]
fn startup_failure_equality_checks_the_original_probe() {
    use cma_runtime_wire::runtime::RuntimeHandle;
    use cma_sandbox_contract::error::{RuntimeStartupFailure, RuntimeStartupProbe};

    let probe = RuntimeStartupProbe {
        runtime: RuntimeHandle("fixture-runtime".into()),
        sandbox_id: "fixture-sandbox".into(),
        generation: 2,
        next_probe_at: tokio::time::Instant::now(),
    };
    let failure = RuntimeStartupFailure::new(RuntimeStartupFailureClass::Terminated, 3);
    let registered = failure.clone().with_probe(probe.clone());
    assert_eq!(registered, registered.clone());
    assert_ne!(registered, failure);
    assert_ne!(
        registered,
        failure.clone().with_probe(RuntimeStartupProbe {
            next_probe_at: probe.next_probe_at + std::time::Duration::from_secs(1),
            ..probe.clone()
        }),
    );
    assert_ne!(
        registered,
        failure.with_probe(RuntimeStartupProbe { generation: 3, ..probe.clone() }),
    );
    assert_ne!(
        registered,
        RuntimeStartupFailure::new(RuntimeStartupFailureClass::OutOfMemory, 3).with_probe(probe),
    );
}

#[test]
fn metrics_adapter_errors_keep_the_category_and_diagnostic() {
    use cma_sandbox_contract::error::AdapterError;
    use cma_sandbox_contract::sandbox_metrics::MetricsExportError;

    assert_eq!(
        MetricsExportError::InvalidSelection.to_string(),
        "invalid bounded monitoring selection",
    );
    assert_eq!(
        MetricsExportError::InvalidResponse.to_string(),
        "monitoring response is incomplete, ambiguous or invalid",
    );

    assert_eq!(
        AdapterError::from(MetricsExportError::InvalidSelection),
        AdapterError::Rejected("invalid bounded monitoring selection".into()),
    );
    assert_eq!(
        AdapterError::from(MetricsExportError::InvalidResponse),
        AdapterError::Unavailable("monitoring response is incomplete, ambiguous or invalid".into()),
    );
}
