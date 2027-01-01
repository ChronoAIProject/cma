use layer2_core::sandbox::{Sandbox, SandboxStoreError};
use layer3_adapter::wire::v4::{
    InitializeWorkspaceResponse, RemoveWorkspaceReceipt, RemoveWorkspaceRequest,
    RemoveWorkspaceResponse,
};
use layer3_adapter::{
    AdapterCapabilities, AdapterError, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, RuntimeAdoptionRequest, RuntimeHandle, RuntimeInspection, RuntimeLifecycle,
    RuntimeObservation, RuntimeStatus, SandboxAdapter, SandboxSpec,
};
use std::sync::Mutex;

pub(super) struct RemovalReceiver {
    parent: Sandbox,
    initialized: InitializeWorkspaceResponse,
    requests: Mutex<Vec<RemoveWorkspaceRequest>>,
}

impl RemovalReceiver {
    pub(super) fn new(parent: Sandbox, initialized: InitializeWorkspaceResponse) -> Self {
        Self {
            parent,
            initialized,
            requests: Mutex::new(Vec::new()),
        }
    }

    pub(super) fn assert_first_removal(&self, result: &Result<bool, SandboxStoreError>) {
        let requests = self.requests.lock().unwrap();
        let [remove] = requests.as_slice() else {
            panic!(
                "expected one RemoveWorkspace request, got {} ({result:?})",
                requests.len()
            );
        };
        assert!(
            remove.authority_fence > self.initialized.authority_fence,
            "first RemoveWorkspace fence {} did not exceed warm InitializeWorkspace fence {}",
            remove.authority_fence,
            self.initialized.authority_fence,
        );
        assert_eq!(
            remove.request.workspace_id,
            self.initialized.receipt.workspace.workspace_id
        );
    }
}

#[async_trait::async_trait]
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for RemovalReceiver {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    async fn inspect_runtime(
        &self,
        request: &RuntimeAdoptionRequest,
    ) -> layer3_adapter::Result<Option<RuntimeInspection>> {
        let parent = &self.parent;
        let runtime = parent.runtime.as_ref().unwrap();
        assert_eq!(request.handle.as_str(), runtime.runtime_id);
        Ok(Some(RuntimeInspection {
            observation: RuntimeObservation {
                sandbox_id: parent.id.to_string(),
                generation: request.generation,
                handle: request.handle.clone(),
                image_sha256: String::new(),
                spec_fingerprint: String::new(),
                runtime_contract: "4".into(),
                lifecycle: RuntimeLifecycle {
                    state: "running".into(),
                    reason: None,
                },
            },
            status: Some(RuntimeStatus {
                sandbox_id: parent.id.to_string(),
                generation: runtime.provision_generation.unwrap(),
                home_identity: parent
                    .lifecycle
                    .home
                    .as_ref()
                    .unwrap()
                    .attachment()
                    .unwrap()
                    .identity()
                    .unwrap(),
                boot_id: runtime.boot_id.clone().unwrap(),
                installation_ready: true,
                credential_ready: true,
                agent_browser: false,
                agent_filesystem: false,
                agent_attachment_upload: false,
                agent_skill_install: false,
                agent_skill_upgrade: false,
                agent_model_catalog: false,
                exact_github_credential_route: false,
                github_repository_scope: false,
                restore_pending: false,
                agent_processes: 0,
                owner_watermark: None,
            }),
        }))
    }

    async fn remove_workspace(
        &self,
        _: &RuntimeHandle,
        request: &RemoveWorkspaceRequest,
    ) -> layer3_adapter::Result<RemoveWorkspaceResponse> {
        self.requests.lock().unwrap().push(request.clone());
        let warm_fence = self.initialized.authority_fence;
        if request.authority_fence < warm_fence {
            return Err(AdapterError::StaleFence {
                current_fence: warm_fence,
            });
        }
        Ok(RemoveWorkspaceResponse::new(
            request.authority_fence,
            RemoveWorkspaceReceipt {
                rt_op_id: request.request.rt_op_id.clone(),
                workspace_id: request.request.workspace_id.clone(),
            },
        ))
    }

    async fn provision(&self, _: &SandboxSpec) -> layer3_adapter::Result<RuntimeHandle> {
        panic!("retained Workspace removal does not provision a runtime")
    }

    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<ConversationUpdate>,
    ) -> layer3_adapter::Result<ConversationChannel> {
        panic!("the adopted Agent is already deleted")
    }

    async fn resources(&self, _: &RuntimeHandle) -> layer3_adapter::Result<ResourceReading> {
        panic!("retained Workspace removal does not sample capacity")
    }

    async fn teardown(&self, _: &RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("Workspace removal retains the Sandbox runtime")
    }
}
