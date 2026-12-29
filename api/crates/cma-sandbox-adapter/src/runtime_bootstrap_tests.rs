use std::collections::BTreeMap;
use std::path::Path;

use super::*;
use crate::{
    wire::{
        v4::{
            AgentProcessPlan, BootstrapRuntimePayload, CommandPlan, CredentialPlan, ReopenAgent,
            RestoreAndReopenBatchPayload, WorkspacePlan,
        },
        FencedReceipt, FencedRequest,
    },
    AgentSlot, CommandReceipt, RuntimeCredential, WorkspaceSource,
};

fn credential() -> CredentialPlan {
    CredentialPlan {
        value: RuntimeCredential::new("synthetic"),
        custody_generation: None,
        github_route: None,
    }
}

#[test]
fn bootstrap_readiness_requires_command_completion_and_exact_authority() {
    let mut request = FencedRequest::new(
        4,
        BootstrapRuntimePayload {
            rt_op_id: "a".repeat(64),
            credential: credential(),
            install: CommandPlan {
                commands: vec![":".into()],
                timeout_seconds: 1,
                total_timeout_seconds: 1,
                output_limit_bytes: 1024,
            },
            default_workspace: WorkspacePlan {
                workspace_id: "workspace".into(),
                name: "project".into(),
                source: WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
        },
    );
    let mut response = FencedReceipt::new(
        4,
        BootstrapRuntimeReceipt {
            rt_op_id: request.request.rt_op_id.clone(),
            default_workspace: PublishedWorkspace {
                workspace_id: "workspace".into(),
                name: "project".into(),
                path: "/home/cma/project".into(),
                resolved_commit: "b".repeat(40),
                source_commit: None,
            },
            install_commands: vec![CommandReceipt {
                index: 0,
                exit_code: 0,
                stdout_sha256: "c".repeat(64),
                stderr_sha256: "c".repeat(64),
            }],
        },
    );
    validate_bootstrap_receipt(&request, &response).unwrap();
    response.authority_fence = 3;
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.authority_fence = 4;
    response.receipt.install_commands[0].exit_code = 1;
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.receipt.install_commands[0].exit_code = 0;
    response.receipt.rt_op_id = "d".repeat(64);
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.receipt.rt_op_id = request.request.rt_op_id.clone();
    response.receipt.default_workspace.path = "foreign/project".into();
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.receipt.default_workspace.path = "/home/cma/project".into();
    assert!(
        validate_bootstrap_receipt_for_home(&request, &response, Path::new("/other/home")).is_err()
    );
    response.receipt.default_workspace.path = "/other/home/project".into();
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    validate_bootstrap_receipt_for_home(&request, &response, Path::new("/other/home")).unwrap();
    response.receipt.default_workspace.path = "/home/cma/project".into();
    response.receipt.default_workspace.resolved_commit = "not-a-commit".into();
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.receipt.default_workspace.resolved_commit = "b".repeat(40);
    let source_commit = "e".repeat(40);
    response.receipt.default_workspace.source_commit = Some(source_commit.clone());
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    request.request.default_workspace.source = WorkspaceSource::Clone {
        url: "https://example.test/repo.git".into(),
        reference: None,
    };
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.receipt.default_workspace.source_commit = None;
    validate_bootstrap_receipt(&request, &response).unwrap();
    request.request.default_workspace.source = WorkspaceSource::RepositorySnapshot {
        url: "https://example.test/repo.git".into(),
        reference: None,
    };
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.receipt.default_workspace.source_commit = Some("malformed".into());
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.receipt.default_workspace.source_commit = Some(source_commit.clone());
    validate_bootstrap_receipt(&request, &response).unwrap();
    request.request.default_workspace.source = WorkspaceSource::PublicRepositorySnapshot {
        url: "https://example.test/repo.git".into(),
        commit: source_commit.clone(),
    };
    response.receipt.default_workspace.source_commit = None;
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.receipt.default_workspace.source_commit = Some("f".repeat(40));
    assert!(validate_bootstrap_receipt(&request, &response).is_err());
    response.receipt.default_workspace.source_commit = Some(source_commit);
    validate_bootstrap_receipt(&request, &response).unwrap();
}

#[test]
fn batch_receipt_preserves_original_conversations_and_isolates_faults() {
    let agents = ["original", "corrupt"].map(|id| ReopenAgent {
        agent_id: AgentSlot::new(id),
        conversation_id: serde_json::from_value(serde_json::json!(id)).unwrap(),
        cwd: "/home/cma/project".into(),
        home: format!("/home/cma/agents/{id}"),
        launch: AgentProcessPlan {
            program: "fixture".into(),
            args: vec![],
            env: BTreeMap::new(),
        },
    });
    let response = FencedReceipt::new(
        7,
        RestoreAndReopenBatchReceipt {
            rt_op_id: "e".repeat(64),
            agents: vec![
                AgentReopenOutcome::Reopened(Reopened {
                    agent_id: agents[0].agent_id.clone(),
                    conversation_id: agents[0].conversation_id.clone(),
                }),
                AgentReopenOutcome::AgentFault(AgentFault {
                    agent_id: agents[1].agent_id.clone(),
                    code: "load_failed".into(),
                    detail: "fixture session unavailable".into(),
                }),
            ],
        },
    );
    let mut request = FencedRequest::new(
        7,
        RestoreAndReopenBatchPayload {
            rt_op_id: response.receipt.rt_op_id.clone(),
            credential: credential(),
            pending_dir_tombstones: vec![],
            agents: agents.to_vec(),
        },
    );
    validate_reopen_batch_receipt(&request, &response).unwrap();
    request.request.agents[0].conversation_id = agents[1].conversation_id.clone();
    assert!(validate_reopen_batch_receipt(&request, &response).is_err());
    request.request.agents[0].conversation_id = agents[0].conversation_id.clone();
    request.request.agents.swap(0, 1);
    assert!(validate_reopen_batch_receipt(&request, &response).is_err());
    request.request.agents.pop();
    assert!(validate_reopen_batch_receipt(&request, &response).is_err());
}

#[test]
fn pool_images_must_explicitly_support_both_runtime_and_assignment_contracts() {
    let mut image = crate::RuntimeImage {
        uri: "registry.example/runtime@sha256:fixture".into(),
        labels: BTreeMap::from([(
            crate::RUNTIME_CONTRACT_LABEL.into(),
            crate::RUNTIME_CONTRACT_VERSION.into(),
        )]),
    };
    assert_eq!(
        admit_pool_image(&image),
        Err(AdapterError::Rejected(
            "image does not support runtime pool assignment".into(),
        ))
    );
    image
        .labels
        .insert(RUNTIME_BOOTSTRAP_LABEL.into(), "2".into());
    assert_eq!(
        admit_pool_image(&image),
        Err(AdapterError::Rejected(
            "image does not support runtime pool assignment".into(),
        ))
    );
    image
        .labels
        .insert(RUNTIME_BOOTSTRAP_LABEL.into(), "1".into());
    admit_pool_image(&image).unwrap();
    image
        .labels
        .insert(crate::RUNTIME_CONTRACT_LABEL.into(), "2".into());
    image.labels.remove(RUNTIME_BOOTSTRAP_LABEL);
    assert_eq!(
        admit_pool_image(&image),
        Err(AdapterError::RuntimeContractMismatch(
            crate::RuntimeContractMismatch {
                image: image.uri.clone(),
                expected: "4".into(),
                found: Some("2".into()),
            }
        ))
    );
}

fn request() -> RuntimeBootstrapRequest {
    RuntimeBootstrapRequest {
        version: RUNTIME_BOOTSTRAP_VERSION,
        staging_startup_failure: None,
        staging_startup_confirmed: false,
        pod_uid: "original-pod".into(),
        environment: BTreeMap::from([
            ("CHRONO_SANDBOX_ID".into(), "sbx_original".into()),
            ("CHRONO_RUNTIME_GENERATION".into(), "1".into()),
            ("CHRONO_RUNTIME_HOME_IDENTITY".into(), "a".repeat(43)),
            ("CHRONO_RUNTIME_CONTROL_TOKEN".into(), "b".repeat(64)),
        ]),
    }
}

#[test]
fn assignment_and_receipt_pin_pod_identity_and_all_configuration_without_debug_disclosure() {
    let original = request();
    let receipt = RuntimeBootstrapReceipt::for_request(&original).unwrap();
    receipt.validate_for(&original).unwrap();
    assert_eq!(
        serde_json::from_slice::<RuntimeBootstrapRequest>(&serde_json::to_vec(&original).unwrap())
            .unwrap(),
        original
    );
    assert!(!format!("{original:?}").contains(&"b".repeat(64)));
    for field in [
        "CHRONO_SANDBOX_ID",
        "CHRONO_RUNTIME_HOME_IDENTITY",
        "CHRONO_RUNTIME_CONTROL_TOKEN",
        "CHRONO_RUNTIME_GENERATION",
    ] {
        let mut changed = original.clone();
        changed
            .environment
            .get_mut(field)
            .unwrap()
            .replace_range(..1, "2");
        assert!(receipt.validate_for(&changed).is_err(), "{field}");
    }
    let mut changed = original.clone();
    changed.pod_uid = "replacement-pod".into();
    assert!(receipt.validate_for(&changed).is_err());
}

#[test]
fn assignment_refuses_missing_authority_reserved_bootstrap_overrides_and_oversized_input() {
    for field in [
        "CHRONO_SANDBOX_ID",
        "CHRONO_RUNTIME_HOME_IDENTITY",
        "CHRONO_RUNTIME_CONTROL_TOKEN",
        "CHRONO_RUNTIME_GENERATION",
    ] {
        let mut changed = request();
        changed.environment.remove(field);
        assert!(changed.validate().is_err(), "{field}");
    }
    for (name, value) in [
        ("CHRONO_RUNTIME_GENERATION", "0"),
        ("CHRONO_RUNTIME_GENERATION", "01"),
        ("CHRONO_RUNTIME_GENERATION", "-1"),
        ("CHRONO_RUNTIME_POD_UID", "spoofed"),
        ("CHRONO_RUNTIME_BOOTSTRAP_SOCKET", "/tmp/other"),
        ("1INVALID", "invalid"),
        ("NULL_BYTE", "a\0b"),
    ] {
        let mut changed = request();
        changed.environment.insert(name.into(), value.into());
        assert!(changed.validate().is_err(), "{name}");
    }
    let mut changed = request();
    for index in 0..8 {
        changed
            .environment
            .insert(format!("LARGE_{index}"), "x".repeat(16 * 1024));
    }
    assert!(changed.validate().is_err());
    for value in ["", "../pod", "other:pod", "-pod", "pod-"] {
        let mut changed = request();
        changed.pod_uid = value.into();
        assert!(changed.validate().is_err());
    }
}
