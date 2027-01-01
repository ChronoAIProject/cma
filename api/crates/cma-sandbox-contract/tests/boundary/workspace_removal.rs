use cma_sandbox_contract::workspace_removal::validation::{
    accepts_removal_request, same_removal_receipt, same_workspace_writer,
    supports_removal_protocol, RemovalWriter,
};

#[test]
fn workspace_removal_requires_live_authority_and_exact_canonical_operation() {
    let writer = |boot_id| RemovalWriter {
        sandbox_id: "sandbox",
        generation: 2,
        home_identity: "original-home",
        boot_id,
        installation_ready: true,
        credential_ready: true,
        restore_pending: false,
    };
    assert!(same_workspace_writer(
        writer("original"),
        writer("original")
    ));
    assert!(!same_workspace_writer(
        writer("original"),
        writer("replacement")
    ));
    assert!(supports_removal_protocol(1));
    assert!(!supports_removal_protocol(0));
    assert!(!supports_removal_protocol(2));

    assert!(accepts_removal_request(
        true,
        true,
        false,
        b"workspace:original:remove:v1",
        b"original",
        || true
    ));
    assert!(!accepts_removal_request(
        true,
        true,
        true,
        b"workspace:original:remove:v1",
        b"original",
        || panic!("pending restore must refuse before hashing")
    ));
    assert!(!accepts_removal_request(
        true,
        true,
        false,
        b"workspace:original:remove:v1",
        b"successor",
        || true
    ));
    assert!(!accepts_removal_request(
        true,
        true,
        false,
        b"workspace:original:remove:v1:retry",
        b"original",
        || true
    ));
    assert!(!accepts_removal_request(
        true,
        true,
        false,
        b"workspace:original:remove:v1",
        b"original",
        || false
    ));
    assert!(same_removal_receipt(
        ("op", "hash", "original"),
        ("op", "hash", "original")
    ));
    assert!(!same_removal_receipt(
        ("op", "hash", "original"),
        ("op", "hash", "successor")
    ));
}

#[test]
fn removal_observation_requires_both_current_writer_and_exact_receipt() {
    use cma_runtime_wire::{
        runtime_status::RuntimeStatus,
        workspace::{WorkspaceRemoveReceipt, WorkspaceRemoveRequest},
    };
    use cma_sandbox_contract::error::AdapterError;
    use cma_sandbox_contract::workspace_removal::{
        WorkspaceRemovalObservation, WorkspaceRemovalOutcome, WorkspaceRemovalRequest,
    };

    let request = WorkspaceRemovalRequest {
        runtime: RuntimeStatus {
            agent_filesystem: false,
            agent_attachment_upload: false,
            agent_skill_install: false,
            agent_skill_upgrade: false,
            agent_model_catalog: false,
            agent_browser: false,
            exact_github_credential_route: false,
            github_repository_scope: false,
            sandbox_id: "sandbox".into(),
            generation: 2,
            home_identity: "a".repeat(43),
            boot_id: "b".repeat(32),
            installation_ready: true,
            credential_ready: true,
            restore_pending: false,
            agent_processes: 2,
            owner_watermark: None,
        },
        request: WorkspaceRemoveRequest::new(
            "workspace:wks_target:remove:v1",
            "wks_target",
            "target",
        ),
    };
    let mut observation = WorkspaceRemovalObservation {
        runtime: request.runtime.clone(),
        receipt: WorkspaceRemoveReceipt {
            operation_id: request.request.operation_id.clone(),
            request_sha256: request.request.request_sha256.clone(),
            workspace_id: request.request.workspace_id.clone(),
        },
        outcome: WorkspaceRemovalOutcome::CurrentlyAbsent,
    };
    let encoded = serde_json::to_value(&request).unwrap();
    assert_eq!(encoded["request"]["workspace_id"], "wks_target");
    assert_eq!(
        serde_json::from_value::<WorkspaceRemovalRequest>(encoded.clone()).unwrap(),
        request
    );
    let mut unknown = encoded;
    unknown["unexpected"] = serde_json::Value::Bool(true);
    assert!(serde_json::from_value::<WorkspaceRemovalRequest>(unknown).is_err());
    assert_eq!(observation.validate_for(&request), Ok(()));
    let rejected = Err(AdapterError::Rejected(
        "Workspace removal evidence does not prove the exact current runtime and canonical operation".into(),
    ));

    observation.runtime.boot_id = "c".repeat(32);
    assert_eq!(observation.validate_for(&request), rejected);

    observation.runtime.boot_id.clone_from(&request.runtime.boot_id);
    observation.receipt.workspace_id = "wks_other".into();
    assert_eq!(observation.validate_for(&request), rejected);
}
