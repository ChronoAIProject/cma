use cma_sandbox_ops::workspace_worker::{
    prepared::{
        accepts_prepared_completion, transfer_is_eligible, valid_prepare_receipt,
        valid_setup_receipt, validate_prepared_inspection,
    },
    prepared_rules::{valid_commit, valid_sha256, workspace_hex},
};
use layer2_core::sandbox::{
    store::WorkspacePreparationCompletion, ProvisioningExecution, SandboxStoreError,
    WorkspaceOrigin,
};
use layer3_adapter::{
    AdapterError, CommandReceipt, RuntimeHandle, RuntimeInspection, RuntimeLifecycle,
    RuntimeObservation, SetupReceipt, WorkspaceReceipt, WorkspaceRequest, WorkspaceSetupRequest,
    WorkspaceSource,
};

use super::{runtime_authority_fixture, worker_custody::workspace_fixture};

#[test]
fn only_the_first_profile_workspace_can_transfer() {
    let (sandbox, _) = runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    assert!(!transfer_is_eligible(&workspace));
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 1 };
    assert!(!transfer_is_eligible(&workspace));
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    assert!(transfer_is_eligible(&workspace));
}

#[test]
fn runtime_inspection_preserves_refusal_order() {
    let (mut sandbox, process) = runtime_authority_fixture();
    let mut inspection = RuntimeInspection {
        observation: RuntimeObservation {
            sandbox_id: "sbx_authority".into(),
            generation: 1,
            handle: RuntimeHandle::new("runtime-old"),
            image_sha256: String::new(),
            spec_fingerprint: String::new(),
            runtime_contract: String::new(),
            lifecycle: RuntimeLifecycle {
                state: "Running".into(),
                reason: None,
            },
        },
        status: Some(process.clone()),
    };
    assert!(validate_prepared_inspection(&sandbox, &inspection).is_ok());

    inspection.status = None;
    inspection.observation.handle = RuntimeHandle::new("runtime-other");
    assert!(
        matches!(validate_prepared_inspection(&sandbox, &inspection), Err(AdapterError::Rejected(message)) if message == "prepared runtime status missing")
    );

    let mut bad = process.clone();
    bad.generation = 9;
    bad.installation_ready = false;
    inspection.status = Some(bad);
    assert!(
        matches!(validate_prepared_inspection(&sandbox, &inspection), Err(AdapterError::Unavailable(message)) if message == "prepared Workspace runtime is no longer ready")
    );
    inspection.observation.handle = RuntimeHandle::new("runtime-old");
    assert!(
        matches!(validate_prepared_inspection(&sandbox, &inspection), Err(AdapterError::Rejected(message)) if message == "prepared runtime identity invalid")
    );

    let mut replaced = process.clone();
    replaced.boot_id = "b".repeat(32);
    inspection.status = Some(replaced);
    assert!(
        matches!(validate_prepared_inspection(&sandbox, &inspection), Err(AdapterError::Unavailable(message)) if message == "prepared Workspace runtime is no longer ready")
    );

    let mut restoring = process;
    restoring.restore_pending = true;
    restoring.installation_ready = false;
    restoring.agent_processes = 0;
    inspection.status = Some(restoring);
    assert!(
        matches!(validate_prepared_inspection(&sandbox, &inspection), Err(AdapterError::Unavailable(message)) if message == "prepared Workspace runtime is no longer ready")
    );

    sandbox.runtime = None;
    inspection.status = None;
    assert!(
        matches!(validate_prepared_inspection(&sandbox, &inspection), Err(AdapterError::Rejected(message)) if message == "prepared runtime missing")
    );
}

#[test]
fn publication_requires_exact_empty_workspace_receipts() {
    let (sandbox, _) = runtime_authority_fixture();
    let mut workspace = workspace_fixture(&sandbox);
    let prepare = prepare_receipt(&WorkspaceRequest::with_clone_depth(
        "workspace:workspace-original:prepare:v1",
        "workspace-original",
        "project",
        WorkspaceSource::Init,
        31,
    ));
    let setup = WorkspaceSetupRequest::with_timeouts(
        "workspace:workspace-original:setup:v1",
        "workspace-original",
        "project",
        Vec::new(),
        36,
        80,
        layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
    );
    let mut completed = WorkspacePreparationCompletion {
        prepare,
        setup: SetupReceipt {
            operation_id: "workspace:workspace-original:setup:v1".into(),
            request_sha256: setup.request_sha256,
            workspace_id: "workspace-original".into(),
            commands: Vec::new(),
        },
    };
    assert!(
        matches!(accepts_prepared_completion(&workspace, &completed), Err(SandboxStoreError::Corrupt(message)) if message == "prepared Workspace execution missing")
    );
    workspace.work.execution = Some(ProvisioningExecution {
        clone_depth: 31,
        command_timeout_seconds: 36,
        total_timeout_seconds: 80,
    });
    assert!(accepts_prepared_completion(&workspace, &completed).unwrap());

    let old_prepare_id = std::mem::replace(
        &mut completed.prepare.operation_id,
        "workspace:workspace-original:setup:v1".into(),
    );
    assert!(!accepts_prepared_completion(&workspace, &completed).unwrap());
    completed.prepare.operation_id = old_prepare_id;

    let old_setup_id = std::mem::replace(
        &mut completed.setup.operation_id,
        "workspace:workspace-original:prepare:v1".into(),
    );
    assert!(!accepts_prepared_completion(&workspace, &completed).unwrap());
    completed.setup.operation_id = old_setup_id;

    completed.prepare.workspace_id = "workspace-other".into();
    assert!(!accepts_prepared_completion(&workspace, &completed).unwrap());
    completed.prepare.workspace_id = "workspace-original".into();
    completed.setup.commands.push(successful_command(0));
    assert!(!accepts_prepared_completion(&workspace, &completed).unwrap());
    completed.setup.commands.clear();

    workspace.source = layer2_core::sandbox::WorkspaceSource::GitRepository {
        url: "https://github.com/example/project".into(),
        reference: None,
    };
    assert!(!accepts_prepared_completion(&workspace, &completed).unwrap());
}

#[test]
fn prepare_receipts_bind_the_entire_request_identity() {
    let pin = "a".repeat(40);
    let request = WorkspaceRequest::new(
        "prepare",
        "workspace-original",
        "project",
        WorkspaceSource::RepositorySnapshot {
            url: "https://github.com/example/project".into(),
            reference: Some(pin.clone()),
        },
    );
    let mut receipt = prepare_receipt(&request);
    assert!(!valid_prepare_receipt(
        &request,
        &receipt,
        "/home/cma/project"
    ));
    receipt.source_commit = Some("b".repeat(40));
    assert!(valid_prepare_receipt(
        &request,
        &receipt,
        "/home/cma/project"
    ));
    let mut connected = request;
    connected.repository_connection_id = Some("connection".into());
    assert!(!valid_prepare_receipt(
        &connected,
        &receipt,
        "/home/cma/project"
    ));
    receipt.source_commit = Some(pin.clone());
    assert!(valid_prepare_receipt(
        &connected,
        &receipt,
        "/home/cma/project"
    ));
    receipt.resolved_commit = "g".repeat(40);
    assert!(!valid_prepare_receipt(
        &connected,
        &receipt,
        "/home/cma/project"
    ));
    receipt.resolved_commit = "d".repeat(40);
    assert!(!valid_prepare_receipt(
        &connected,
        &receipt,
        "/home/cma/foreign"
    ));

    let public = WorkspaceRequest::new(
        "prepare",
        "workspace-original",
        "project",
        WorkspaceSource::PublicRepositorySnapshot {
            url: "https://github.com/example/project".into(),
            commit: pin.clone(),
        },
    );
    let mut receipt = prepare_receipt(&public);
    receipt.source_commit = Some(pin);
    assert!(valid_prepare_receipt(
        &public,
        &receipt,
        "/home/cma/project"
    ));
    let source_commit = receipt.source_commit.replace("e".repeat(40));
    assert!(!valid_prepare_receipt(
        &public,
        &receipt,
        "/home/cma/project"
    ));
    receipt.source_commit = source_commit;
    receipt.request_sha256 = "c".repeat(64);
    assert!(!valid_prepare_receipt(
        &public,
        &receipt,
        "/home/cma/project"
    ));
}

#[test]
fn workspace_receipt_hex_preserves_legacy_spelling() {
    assert!(workspace_hex(b"aB1", 3));
    assert!(!workspace_hex(b"aG1", 3));
    assert!(!workspace_hex(b"aB1", 4));
    assert!(valid_commit("aB".repeat(20).as_bytes()));
    assert!(valid_commit("aB".repeat(32).as_bytes()));
    assert!(!valid_commit("aB".repeat(21).as_bytes()));
    assert!(!valid_commit("é".repeat(20).as_bytes()));
    assert!(valid_sha256("aB".repeat(32).as_bytes()));
    assert!(!valid_sha256("aB".repeat(20).as_bytes()));
}

#[test]
fn setup_receipts_require_exact_successful_command_proof() {
    let request = WorkspaceSetupRequest::new(
        "setup",
        "workspace-original",
        "project",
        vec!["one".into(), "two".into()],
    );
    let mut receipt = SetupReceipt {
        operation_id: "setup".into(),
        request_sha256: request.request_sha256.clone(),
        workspace_id: "workspace-original".into(),
        commands: vec![successful_command(0), successful_command(1)],
    };
    assert!(valid_setup_receipt(&request, &receipt));
    receipt.commands.swap(0, 1);
    assert!(!valid_setup_receipt(&request, &receipt));
    receipt.commands.swap(0, 1);
    receipt.commands[1].exit_code = 1;
    assert!(!valid_setup_receipt(&request, &receipt));
    receipt.commands[1].exit_code = 0;
    receipt.commands[1].stdout_sha256 = "é".repeat(32);
    assert!(!valid_setup_receipt(&request, &receipt));
    receipt.commands[1] = successful_command(1);
    receipt.commands[0].stderr_sha256 = "g".repeat(64);
    assert!(!valid_setup_receipt(&request, &receipt));
    receipt.commands[0] = successful_command(0);
    receipt.commands.pop();
    assert!(!valid_setup_receipt(&request, &receipt));
}

fn prepare_receipt(request: &WorkspaceRequest) -> WorkspaceReceipt {
    WorkspaceReceipt {
        operation_id: request.operation_id.clone(),
        request_sha256: request.request_sha256.clone(),
        workspace_id: request.workspace_id.clone(),
        name: request.name.clone(),
        path: "/home/cma/project".into(),
        resolved_commit: "d".repeat(40),
        source_commit: None,
    }
}

fn successful_command(index: u32) -> CommandReceipt {
    CommandReceipt {
        index,
        exit_code: 0,
        stdout_sha256: "a".repeat(64),
        stderr_sha256: "B".repeat(64),
    }
}

#[tokio::test]
async fn inspects_exact_retained_runtime_once() {
    use cma_sandbox_ops::workspace_worker::{
        prepared::inspect_prepared,
        prepared_transfer::{
            publish_prepared_transfer, read_prepared_transfer, PreparedTransferFailure,
        },
    };
    use layer2_core::sandbox::store::{
        InMemorySandboxStore, SandboxStore, WorkspaceStore, WorkspaceWorkerStore,
    };
    use layer3_adapter::{
        AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationUpdate,
        ResourceReading, RuntimeAdoptionRequest, SandboxAdapter, SandboxSpec,
    };
    use std::sync::Mutex;
    use std::time::{Duration, SystemTime};

    struct RecordingRuntime {
        calls: Mutex<Vec<RuntimeAdoptionRequest>>,
        observation: Option<RuntimeInspection>,
    }

    #[async_trait::async_trait]
    impl SandboxAdapter for RecordingRuntime {
        fn capabilities(&self) -> AdapterCapabilities {
            AdapterCapabilities::default()
        }

        async fn inspect_runtime(
            &self,
            request: &RuntimeAdoptionRequest,
        ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
            self.calls.lock().unwrap().push(request.clone());
            Ok(self.observation.clone())
        }

        async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
            panic!("prepared transfer cannot provision a new runtime");
        }

        async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
            panic!("prepared transfer cannot sample another runtime");
        }

        async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
            panic!("prepared transfer cannot tear down a runtime");
        }

        async fn reconnect_agent(
            &self,
            _: &RuntimeHandle,
            _: u64,
            _: &AgentOpenRequest,
            retained_settings: layer3_adapter::RetainedAgentSettings,
            _: &str,
            _: tokio::sync::mpsc::Sender<ConversationUpdate>,
        ) -> layer3_adapter::Result<ConversationChannel> {
            panic!("prepared transfer cannot reconnect an Agent: {retained_settings:?}");
        }
    }

    let (mut sandbox, _) = runtime_authority_fixture();
    let adapter = RecordingRuntime {
        calls: Mutex::new(Vec::new()),
        observation: None,
    };
    assert!(
        matches!(inspect_prepared(&adapter, &sandbox, "test").await, Err(AdapterError::Unavailable(message)) if message == "prepared runtime absent")
    );
    sandbox.runtime = None;
    assert!(
        matches!(inspect_prepared(&adapter, &sandbox, "test").await, Err(AdapterError::Rejected(message)) if message == "prepared runtime missing")
    );

    let calls = adapter.calls.into_inner().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].handle.as_str(), "runtime-old");
    assert_eq!(calls[0].generation, 1);
    assert_eq!(calls[0].expected_image.as_deref(), Some("image-v1"));

    let (mut parent, process) = runtime_authority_fixture();
    parent.revision = 1;
    let store = InMemorySandboxStore::default();
    let mut workspace = workspace_fixture(&parent);
    assert!(read_prepared_transfer(&store, &workspace)
        .await
        .unwrap()
        .is_none());
    workspace.origin = WorkspaceOrigin::SandboxProfile { index: 0 };
    assert!(read_prepared_transfer(&store, &workspace)
        .await
        .unwrap()
        .is_none());
    store.create_sandbox(parent.clone()).await.unwrap();
    assert!(read_prepared_transfer(&store, &workspace)
        .await
        .unwrap()
        .is_none());
    workspace.origin = WorkspaceOrigin::Manual;
    workspace.work.execution = Some(ProvisioningExecution {
        clone_depth: 31,
        command_timeout_seconds: 36,
        total_timeout_seconds: 80,
    });
    store.create_workspace(workspace.clone()).await.unwrap();
    let now = SystemTime::now();
    let claim = store
        .claim_workspace_work(
            &workspace.id,
            "prepared-fixture",
            layer2_core::rfc3339_at(now),
            layer2_core::rfc3339_at(now + Duration::from_secs(60)),
        )
        .await
        .unwrap()
        .unwrap();

    let prepare = WorkspaceRequest::with_clone_depth(
        "workspace:workspace-original:prepare:v1",
        "workspace-original",
        "project",
        WorkspaceSource::Init,
        31,
    );
    let setup = WorkspaceSetupRequest::with_timeouts(
        "workspace:workspace-original:setup:v1",
        "workspace-original",
        "project",
        Vec::new(),
        36,
        80,
        layer3_adapter::DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES,
    );
    let completed = WorkspacePreparationCompletion {
        prepare: prepare_receipt(&prepare),
        setup: SetupReceipt {
            operation_id: setup.operation_id,
            request_sha256: setup.request_sha256,
            workspace_id: "workspace-original".into(),
            commands: Vec::new(),
        },
    };
    let adapter = RecordingRuntime {
        calls: Mutex::new(Vec::new()),
        observation: Some(RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: parent.id.to_string(),
                generation: 1,
                handle: RuntimeHandle::new("runtime-old"),
                image_sha256: String::new(),
                spec_fingerprint: String::new(),
                runtime_contract: String::new(),
                lifecycle: RuntimeLifecycle {
                    state: "Running".into(),
                    reason: None,
                },
            },
            status: Some(process),
        }),
    };
    assert!(matches!(
        publish_prepared_transfer(
            &store,
            &adapter,
            "test",
            &workspace,
            &parent,
            completed.clone()
        )
        .await,
        Err(SandboxStoreError::Conflict)
    ));
    assert!(adapter.calls.lock().unwrap().is_empty());

    let mut wrong = completed.clone();
    wrong.setup.workspace_id.push_str("-foreign");
    assert!(matches!(
        publish_prepared_transfer(&store, &adapter, "test", &claim, &parent, wrong).await,
        Ok(Err(PreparedTransferFailure::InvalidReceipt))
    ));
    assert_eq!(
        store.get_workspace(&claim.id).await.unwrap(),
        Some(claim.clone())
    );
    assert_eq!(adapter.calls.lock().unwrap().len(), 1);

    assert!(matches!(
        publish_prepared_transfer(&store, &adapter, "test", &claim, &parent, completed.clone())
            .await,
        Ok(Ok(()))
    ));
    let saved = store.get_workspace(&claim.id).await.unwrap().unwrap();
    assert_eq!(saved.status, layer2_core::sandbox::WorkspaceStatus::Ready);
    assert_eq!(
        saved.resolved_commit,
        Some(completed.prepare.resolved_commit)
    );
    assert_eq!(adapter.calls.into_inner().unwrap().len(), 2);
}
