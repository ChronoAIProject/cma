use super::memory::lifecycle_tests::{bootstrap_request, fixture, open_request};
use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::hosted::live::HostedDeployment;
use crate::wire::{v4::*, FencedRequest};
use crate::{
    AdapterError, AgentOpenRequest, AgentSlot, RuntimeCredential, RuntimeImage, RuntimeOptions,
    SandboxAdapter, SandboxSpec, RUNTIME_CONTRACT_LABEL, RUNTIME_CONTRACT_VERSION,
};

fn sandbox_spec(own_credential: bool) -> SandboxSpec {
    SandboxSpec {
        sandbox_id: "sandbox-test".into(),
        own_credential,
        environment: std::collections::BTreeMap::from([("PROJECT_MODE".into(), "research".into())]),
        reaches: vec!["api-github".into(), "ornn-api".into()],
        created_by: Some("control-plane-test".into()),
        ..SandboxSpec::default()
    }
}

#[tokio::test]
async fn contract_label_is_exact_and_capabilities_do_not_follow_the_image_name() {
    let malformed = format!("0{RUNTIME_CONTRACT_VERSION}");
    let mut bad = CodexSandboxSpec::default();
    bad.deployment.image = RuntimeImage {
        uri: format!("codex-contract-{RUNTIME_CONTRACT_VERSION}-in-its-name"),
        labels: std::collections::BTreeMap::from([(
            RUNTIME_CONTRACT_LABEL.into(),
            malformed.clone(),
        )]),
    };
    let (adapter, backend) = CodexAdapter::in_memory(bad);
    assert_eq!(
        adapter.capabilities(),
        crate::AdapterCapabilities::default()
    );
    let error = adapter
        .provision(&sandbox_spec(false))
        .await
        .expect_err("non-exact contract label must fail");
    let AdapterError::RuntimeContractMismatch(mismatch) = error else {
        panic!("expected typed contract mismatch");
    };
    assert_eq!(mismatch.expected, RUNTIME_CONTRACT_VERSION);
    assert_eq!(mismatch.found.as_deref(), Some(malformed.as_str()));
    assert!(backend.requests().await.is_empty());

    let mut good = CodexSandboxSpec::default();
    good.deployment.image.uri = "an-arbitrary-image-name".into();
    let capabilities = good.deployment.capabilities();
    assert!(capabilities.conversation);
    assert!(!capabilities.snapshot);
    assert!(capabilities.per_agent_home);
}

#[tokio::test]
async fn provisioning_replay_reuses_only_the_exact_sandbox_specification() {
    let (adapter, backend, first, receiver) = fixture().await;
    let mut spec = SandboxSpec {
        sandbox_id: receiver.sandbox_id.clone(),
        ..SandboxSpec::default()
    };
    assert_eq!(adapter.provision(&spec).await.unwrap(), first);
    adapter
        .bootstrap_runtime(&first, &bootstrap_request(&receiver, "replay-bootstrap"))
        .await
        .unwrap();
    spec.created_by = Some("control-plane-after-rollout".into());
    assert_eq!(adapter.provision(&spec).await.unwrap(), first);
    assert!(backend.snapshot(&first).await.unwrap().credential_delivered);

    spec.capacity.cpu_millis += 1;
    assert!(matches!(
        adapter.provision(&spec).await,
        Err(AdapterError::Rejected(_))
    ));
}

fn rotation(
    receiver: &RuntimeIdentity,
    id: String,
    generation: u64,
    fence: u64,
) -> RotateCredentialRequest {
    FencedRequest::new_v4(
        fence,
        RotateCredentialPayload {
            rt_op_id: id,
            credential: CredentialPlan {
                value: RuntimeCredential::new("fixture-replacement"),
                custody_generation: Some(generation),
                github_route: None,
            },
        },
        MutationProvenance {
            originating_fence: fence,
            runtime: receiver.clone(),
            workspace_id: None,
        },
    )
}

#[tokio::test]
async fn runtime_enforces_credential_order_after_adapter_side_failures() {
    let (adapter, backend, handle, receiver) = fixture().await;
    assert!(matches!(
        adapter
            .rotate_credential(&handle, &rotation(&receiver, "b".repeat(64), 2, 3))
            .await,
        Err(AdapterError::Rejected(_))
    ));

    let mut invalid = bootstrap_request(&receiver, "invalid-bootstrap");
    invalid.request.install.timeout_seconds = 0;
    assert!(matches!(
        adapter.bootstrap_runtime(&handle, &invalid).await,
        Err(AdapterError::Rejected(_))
    ));
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert!(!snapshot.credential_delivered);
    assert!(snapshot.workspaces.is_empty());

    let mut request = bootstrap_request(&receiver, "first-bootstrap");
    request.authority_fence = 4;
    request.provenance.as_mut().unwrap().originating_fence = 4;
    backend.corrupt_next_install_receipt();
    assert!(matches!(
        adapter.bootstrap_runtime(&handle, &request).await,
        Err(AdapterError::Rejected(_))
    ));
    let receipt = adapter.bootstrap_runtime(&handle, &request).await.unwrap();
    assert_eq!(receipt.receipt.rt_op_id, request.request.rt_op_id);
    assert_eq!(
        adapter.bootstrap_runtime(&handle, &request).await.unwrap(),
        receipt
    );
    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert!(snapshot.credential_delivered);
    assert_eq!(snapshot.workspaces.len(), 1);
}

#[tokio::test]
async fn recreated_adapter_uses_the_reattached_runtime_lifecycle() {
    let (adapter, backend, handle, receiver) = fixture().await;
    let bootstrap = bootstrap_request(&receiver, "recreated-bootstrap");
    let first = adapter
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();
    let open = open_request(&receiver, "agent-1");
    let opened = adapter.open_agent_complete(&handle, &open).await.unwrap();
    let before = backend.snapshot(&handle).await.unwrap();
    drop(adapter);

    let recreated = CodexAdapter::with_backend(backend.clone(), CodexSandboxSpec::default());
    let provisioned = recreated
        .provision(&SandboxSpec {
            sandbox_id: receiver.sandbox_id,
            ..SandboxSpec::default()
        })
        .await
        .unwrap();
    assert_eq!(provisioned, handle);
    assert_eq!(
        recreated
            .bootstrap_runtime(&handle, &bootstrap)
            .await
            .unwrap(),
        first
    );
    assert_eq!(
        recreated.open_agent_complete(&handle, &open).await.unwrap(),
        opened
    );
    let mut changed = open;
    changed
        .request
        .launch
        .args
        .push("different-argument".into());
    assert!(matches!(
        recreated.open_agent_complete(&handle, &changed).await,
        Err(AdapterError::OperationIdentityConflict(_))
    ));
    assert_eq!(backend.snapshot(&handle).await.unwrap(), before);
}

#[tokio::test]
async fn a_failed_credential_rotation_keeps_the_installed_generation_usable() {
    let (adapter, backend, handle, receiver) = fixture().await;
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "rotation-bootstrap"))
        .await
        .unwrap();

    assert!(matches!(
        adapter
            .rotate_credential(&handle, &rotation(&receiver, "b".repeat(64), 1, 3))
            .await,
        Err(AdapterError::Rejected(_))
    ));
    assert!(
        backend
            .snapshot(&handle)
            .await
            .unwrap()
            .credential_delivered
    );
    adapter.resources(&handle).await.unwrap();
    let rotate = rotation(&receiver, "c".repeat(64), 2, 4);
    assert!(
        adapter
            .rotate_credential(&handle, &rotate)
            .await
            .unwrap()
            .receipt
            .installed
    );
}

#[tokio::test]
async fn a_trait_object_drives_two_agents_in_distinct_worktrees_end_to_end() {
    let (concrete, backend, handle, receiver) = fixture().await;
    let adapter: &dyn SandboxAdapter<crate::ConcreteSandboxAdapterTypes> = &concrete;
    adapter
        .bootstrap_runtime(
            &handle,
            &bootstrap_request(&receiver, "two-agents-bootstrap"),
        )
        .await
        .unwrap();
    let first = adapter
        .open_agent_complete(&handle, &open_request(&receiver, "agent-1"))
        .await
        .unwrap();
    let second = adapter
        .open_agent_complete(&handle, &open_request(&receiver, "agent-2"))
        .await
        .unwrap();
    assert_ne!(
        first.receipt.conversation_id,
        second.receipt.conversation_id
    );
    assert_ne!(
        first.receipt.resources.worktree_path,
        second.receipt.resources.worktree_path
    );

    for receipt in [&first.receipt, &second.receipt] {
        let request = AgentOpenRequest::new(
            receipt.rt_op_id.clone(),
            RuntimeOptions {
                slot: receipt.resources.agent_id.clone(),
                working_directory: receipt.resources.worktree_path.clone(),
                home_directory: receipt.resources.home.clone(),
                ..RuntimeOptions::default()
            },
            None,
        );
        let (updates, _received) = tokio::sync::mpsc::channel(4);
        let channel = adapter
            .reconnect_agent(
                &handle,
                2,
                &request,
                request.options.permission,
                receipt.conversation_id.0.as_ref(),
                updates,
            )
            .await
            .unwrap();
        assert_eq!(
            channel.conversation_id.as_deref(),
            Some(receipt.conversation_id.0.as_ref())
        );
    }

    let snapshot = backend.snapshot(&handle).await.unwrap();
    assert_eq!(snapshot.agents.len(), 2);
    assert_eq!(snapshot.homes.len(), 2);
    assert_eq!(snapshot.worktrees.len(), 2);
    adapter.teardown(&handle).await.unwrap();
    assert!(backend.snapshot(&handle).await.is_err());
}

#[tokio::test]
async fn removing_an_absent_workspace_blocks_its_delayed_first_initialize() {
    let (adapter, backend, handle, receiver) = fixture().await;
    let bootstrap = bootstrap_request(&receiver, "delayed-workspace-bootstrap");
    adapter
        .bootstrap_runtime(&handle, &bootstrap)
        .await
        .unwrap();
    let origin = |originating_fence| MutationProvenance {
        originating_fence,
        runtime: receiver.clone(),
        workspace_id: None,
    };
    let mut remove = FencedRequest::new_v4(
        2,
        RemoveWorkspacePayload {
            rt_op_id: "a".repeat(64),
            workspace_id: "workspace-old".into(),
            name: "shared".into(),
            agent_slots: Vec::new(),
        },
        origin(2),
    );
    let removed = adapter.remove_workspace(&handle, &remove).await.unwrap();
    let mut delayed = FencedRequest::new_v4(
        1,
        InitializeWorkspacePayload {
            rt_op_id: "b".repeat(64),
            workspace: WorkspacePlan {
                workspace_id: "workspace-old".into(),
                name: "shared".into(),
                source: crate::WorkspaceSource::Init,
                clone_depth: 1,
                repository_connection_id: None,
            },
            setup: CommandPlan {
                commands: Vec::new(),
                ..bootstrap.request.install
            },
        },
        origin(1),
    );
    assert_eq!(
        adapter.initialize_workspace(&handle, &delayed).await,
        Err(AdapterError::StaleFence { current_fence: 2 })
    );
    delayed.authority_fence = 3;
    assert!(matches!(
        adapter.initialize_workspace(&handle, &delayed).await,
        Err(AdapterError::Rejected(_))
    ));
    assert!(!backend
        .snapshot(&handle)
        .await
        .unwrap()
        .workspaces
        .contains_key("shared"));

    let mut successor = delayed;
    successor.authority_fence = 1;
    successor.request.rt_op_id = "c".repeat(64);
    successor.request.workspace.workspace_id = "workspace-next".into();
    let added = adapter
        .initialize_workspace(&handle, &successor)
        .await
        .unwrap();
    remove.authority_fence = 4;
    let replay = adapter.remove_workspace(&handle, &remove).await.unwrap();
    assert_eq!(replay.receipt, removed.receipt);
    assert_eq!(replay.authority_fence, 4);
    assert_eq!(
        backend.snapshot(&handle).await.unwrap().workspaces["shared"],
        added.receipt.workspace
    );
}

#[tokio::test]
async fn every_agent_uses_the_sandbox_wide_model_access_mode() {
    let (adapter, _) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let handle = adapter.provision(&sandbox_spec(true)).await.unwrap();
    let request = AgentOpenRequest::new(
        "a".repeat(64),
        RuntimeOptions {
            own_credential: false,
            working_directory: "/home/cma/repo/.worktrees/wt-1".into(),
            home_directory: "/home/cma/.cma/agents/agent-wrong-mode/home".into(),
            slot: AgentSlot::new("agent-wrong-mode"),
            ..RuntimeOptions::default()
        },
        None,
    );
    let (updates, _received) = tokio::sync::mpsc::channel(4);
    assert!(matches!(
        adapter.reconnect_agent(&handle, 1, &request, request.options.permission, "retained-conversation", updates).await,
        Err(AdapterError::Rejected(detail)) if detail.contains("credential mode differs")
    ));
}

#[test]
fn hosted_request_keeps_size_environment_and_sandbox_reaches() {
    let deployment = HostedDeployment {
        upstream_base_url: "https://models.example/v1".into(),
        platform_base_url: "https://identity.example".into(),
        ..HostedDeployment::default()
    };
    let request = deployment
        .render(&sandbox_spec(false))
        .expect("provider request renders");

    assert_eq!(request.resource_limits["cpu"], "1000m");
    assert_eq!(request.resource_limits["memory"], "1024Mi");
    assert_eq!(request.image.uri, "cma-runtime:dev");
    assert_eq!(request.env["NYXID_URL"], "http://127.0.0.2:9092");
    assert_eq!(
        request.env["NYXID_ACCESS_TOKEN"],
        "local-proxy-no-credential-needed"
    );
    assert_eq!(request.env["CHRONO_SANDBOX_REACHES"], "api-github,ornn-api");
    assert!(!request.env.contains_key("CHRONO_SESSION_REACHES"));
    assert_eq!(request.env["PROJECT_MODE"], "research");
    let fingerprint = &request.metadata["cma/spec-sha256"];
    assert_eq!(fingerprint.len(), 43);
    assert!(fingerprint
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')));
    assert!(request
        .env
        .values()
        .all(|value| value != "opaque-sandbox-key"));
    assert_eq!(request.entrypoint, ["/usr/local/bin/layer4-runtime"]);
}
