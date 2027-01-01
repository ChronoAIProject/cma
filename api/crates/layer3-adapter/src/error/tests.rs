use super::AdapterError;

#[test]
fn access_revoked_keeps_its_type_after_diagnostic_context() {
    let error = AdapterError::AccessRevoked
        .context("credential issuance")
        .context("current authority");
    assert_eq!(error, AdapterError::AccessRevoked);
    assert!(!error.is_runtime_loss());
}

#[test]
fn workspace_discard_keeps_its_receipt_after_diagnostic_context() {
    let error = AdapterError::InitializeWorkspaceDiscarded(
        crate::wire::v4::InitializeWorkspaceFailureEvidence {
            rt_op_id: "a".repeat(64),
            workspace_id: "workspace-1".into(),
            name: "workspace".into(),
            authority_fence: 7,
            reason: "staging discarded".into(),
        },
    );
    assert_eq!(error.clone().context("workspace setup"), error);
    assert_eq!(
        crate::reopen_diagnostics::error_kind(&error),
        "workspace_initialize_discarded"
    );
    assert!(!error.is_runtime_loss());
}

#[test]
fn target_startup_exit_keeps_its_type_after_diagnostic_context() {
    let error = AdapterError::RuntimeTargetStartupExited(super::RuntimeTargetStartupExit {
        sandbox_uid: "sbx-uid-1".into(),
        pod_uid: "pod-uid-1".into(),
        generation: 6,
        target_image: format!("registry.example/runtime@sha256:{}", "b".repeat(64)),
        container_id: format!("containerd://{}", "a".repeat(64)),
        exit_code: 2,
        reason: Some("Error".into()),
    });
    assert_eq!(error.clone().context("target boot"), error);
    assert_eq!(
        crate::reopen_diagnostics::error_kind(&error),
        "runtime_target_startup_exited"
    );
    assert!(!error.is_runtime_loss());
}
