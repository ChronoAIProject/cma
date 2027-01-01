use cma_sandbox_contract::error as contract;
use http::StatusCode;
use layer3_adapter::{
    agent_sandbox::{
        NativeClaimGuardReason, RemoteKubernetesAuth, RemoteKubernetesConfig,
        RuntimeCapacityFailure, RuntimeCapacityReason, RuntimePermitKind, RuntimeWorkloadClass,
    },
    wire::v4::InitializeWorkspaceFailureEvidence,
    AdapterError, AgentSkillUpgradeRefusal, RuntimeCapacityKind, RuntimeContractMismatch,
    RuntimeHandle, RuntimeStartupFailure, RuntimeStartupFailureClass, RuntimeStartupProbe,
    RuntimeTargetStartupExit,
};
use std::error::Error;

#[tokio::test]
async fn remote_kubernetes_configuration_keeps_the_layer3_error_type() {
    use layer3_adapter::agent_sandbox::resolve_kubernetes_connection;

    let validate: fn(&RemoteKubernetesConfig) -> layer3_adapter::Result<()> =
        RemoteKubernetesConfig::validate;
    let mut config = RemoteKubernetesConfig {
        server: "https://native-api.example".into(),
        ca_file: "/fixture/ca.crt".into(),
        auth: RemoteKubernetesAuth::GoogleMetadata,
    };
    assert_eq!(validate(&config), Ok(()));

    config.server.push('/');
    let expected =
        AdapterError::Rejected("native Kubernetes API must be a canonical HTTPS origin".into());
    assert_eq!(validate(&config), Err(expected.clone()));
    let error = resolve_kubernetes_connection(Some(&config)).await.err();
    assert_eq!(error, Some(expected));
}

#[test]
fn typed_capacity_and_startup_hold_keep_their_payloads() {
    let kind: RuntimePermitKind = RuntimeCapacityKind::Stream;
    let reason: RuntimeCapacityReason = contract::RuntimeCapacityReason::QueueFull;
    let failure = RuntimeCapacityFailure {
        kind,
        class: RuntimeWorkloadClass::Continuity,
        reason,
    };
    let canonical: contract::Result<()> = Err(failure.into());
    let legacy: layer3_adapter::Result<()> = canonical;
    let error: AdapterError = legacy.unwrap_err();
    assert_eq!(failure.code(), "runtime_stream_capacity_exhausted");
    assert_eq!(
        error.to_string(),
        "runtime_stream_capacity_exhausted: queue_full"
    );
    assert_eq!(error, AdapterError::RuntimeCapacity(failure));
    assert!(failure.source().is_none());
    assert!(error.source().is_none());
    assert_eq!(error.clone().context("admission"), error);
    assert!(!error.is_runtime_loss());

    let probe = RuntimeStartupProbe {
        runtime: RuntimeHandle::new("fixture-runtime"),
        sandbox_id: "fixture-sandbox".into(),
        generation: 4,
        next_probe_at: tokio::time::Instant::now(),
    };
    let class: RuntimeStartupFailureClass = contract::RuntimeStartupFailureClass::OutOfMemory;
    let failure = RuntimeStartupFailure::new(class, 3);
    assert_eq!(RuntimeStartupFailure::START_LIMIT, 3);
    assert!(failure.probe().is_none());
    let failure = failure.with_probe(probe.clone());
    assert_eq!(failure.probe(), Some(&probe));
    assert_eq!(format!("{probe:?}"), "RuntimeStartupProbe { .. }");
    let error = AdapterError::RuntimeStartupHold(failure);
    assert_eq!(
        error.to_string(),
        "runtime startup hold: out_of_memory; consecutive=3"
    );
    assert!(error.source().is_none());
    assert_eq!(error.clone().context("startup"), error);
    assert!(error.is_runtime_loss());
}

#[test]
fn target_image_and_startup_errors_keep_concrete_conversions() {
    let mismatch: RuntimeContractMismatch = contract::RuntimeContractMismatch {
        image: "fixture-image".into(),
        expected: "4".into(),
        found: Some("3".into()),
    };
    assert!(mismatch.source().is_none());
    let error: AdapterError = mismatch.clone().into();
    assert_eq!(error, AdapterError::RuntimeContractMismatch(mismatch));
    assert_eq!(
        error.to_string(),
        "runtime image fixture-image has contract label Some(\"3\"); expected exactly 4"
    );
    assert!(error.source().is_none());
    assert_eq!(error.clone().context("admission"), error);
    assert!(!error.is_runtime_loss());

    let exit: RuntimeTargetStartupExit = contract::RuntimeTargetStartupExit {
        sandbox_uid: "fixture-sandbox".into(),
        pod_uid: "fixture-pod".into(),
        generation: 4,
        target_image: "fixture-image".into(),
        container_id: "fixture-container".into(),
        exit_code: 17,
        reason: Some("fixture terminal reason".into()),
    };
    assert!(exit.source().is_none());
    let error: AdapterError = exit.clone().into();
    assert_eq!(error, AdapterError::RuntimeTargetStartupExited(exit));
    assert_eq!(
        error.to_string(),
        "target runtime container exited with code 17 before ready (sandbox_uid=fixture-sandbox, pod_uid=fixture-pod, generation=4)"
    );
    assert!(error.source().is_none());
    assert_eq!(error.clone().context("startup"), error);
    assert!(!error.is_runtime_loss());
}

#[test]
fn typed_refusals_keep_wire_payload_and_diagnostic() {
    let evidence: InitializeWorkspaceFailureEvidence =
        contract::InitializeWorkspaceFailureEvidence {
            rt_op_id: "fixture-operation".into(),
            workspace_id: "fixture-workspace".into(),
            name: "checkout".into(),
            authority_fence: 7,
            reason: "staging discarded".into(),
        };
    let reason: NativeClaimGuardReason = contract::NativeClaimGuardReason::Pending;
    let refusal: AgentSkillUpgradeRefusal = contract::AgentSkillUpgradeRefusal::Modified;
    assert!(reason.source().is_none());
    for (error, expected) in [
        (
            AdapterError::NativeClaimNotReady(reason),
            "native claim is not ready: readiness deadline reached after a validated pending observation",
        ),
        (
            AdapterError::InitializeWorkspaceDiscarded(evidence),
            "runtime discarded Workspace initialization: staging discarded",
        ),
        (
            AdapterError::SkillUpgradeRefused(refusal),
            "skill upgrade refused: Save edits outside the skill directory and restore the installed archive's files before retrying.",
        ),
    ] {
        assert_eq!(error.to_string(), expected);
        assert!(error.source().is_none());
        assert_eq!(error.clone().context("request"), error);
        assert!(!error.is_runtime_loss());
    }
}

#[test]
fn fence_conflict_requires_exact_status_and_wire_body() {
    let stale = br#"{"code":"stale_fence","current_fence":9}"#;
    assert_eq!(
        AdapterError::from_v4_conflict(StatusCode::CONFLICT, stale),
        Some(AdapterError::StaleFence { current_fence: 9 })
    );
    assert_eq!(
        AdapterError::from_v4_conflict(StatusCode::UNPROCESSABLE_ENTITY, stale),
        None
    );
    for body in [
        &br#"{"code":"operation_identity_conflict","current_fence":9}"#[..],
        &br#"{"code":"stale_fence","current_fence":-1}"#[..],
        &br#"{"code":"stale_fence","current_fence":9,"extra":0}"#[..],
        &b"invalid JSON"[..],
    ] {
        assert_eq!(
            AdapterError::from_v4_conflict(StatusCode::CONFLICT, body),
            None
        );
    }
    let error = AdapterError::Rejected("fixture detail".into()).context("admission");
    assert_eq!(
        error,
        AdapterError::Rejected("admission: fixture detail".into())
    );
}

#[tokio::test]
async fn nested_continuity_reads_use_reserve_and_failure_is_not_runtime_loss() {
    use layer3_adapter::agent_sandbox::{
        RuntimeCapacityAuthority, RuntimeCapacityConfig, RuntimeWorkloadScope,
    };
    use RuntimePermitKind::Request;
    use RuntimeWorkloadClass::{Continuity, Ordinary};

    let authority = RuntimeCapacityAuthority::new(RuntimeCapacityConfig {
        stream_limit: 3,
        stream_reserve: 1,
        request_limit: 3,
        request_reserve: 1,
        request_queue_limit: 2,
        ..Default::default()
    })
    .unwrap();
    let held: Vec<_> = (0..2)
        .map(|_| authority.try_acquire(Request, Ordinary).unwrap())
        .collect();
    let permit = Continuity
        .scope(authority.acquire_request(Ordinary))
        .await
        .unwrap();
    let failure = Continuity
        .scope(authority.acquire_request(Ordinary))
        .await
        .unwrap_err();
    assert_eq!(failure.class, Continuity);
    let error = AdapterError::from(failure).context("reopen");
    assert!(!error.is_runtime_loss());
    assert!(matches!(error, AdapterError::RuntimeCapacity(_)));
    drop((permit, held));
}
