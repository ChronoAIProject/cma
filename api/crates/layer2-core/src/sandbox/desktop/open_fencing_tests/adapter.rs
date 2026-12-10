use super::*;
use layer3_adapter::{
    AdapterCapabilities, AgentCloseRequest, AgentHomeRemoveRequest, AgentHomeRequest,
    AgentOpenRequest, AgentSlot, CheckpointReceipt, CheckpointRequest, ConversationChannel,
    ConversationSnapshot, ConversationUpdate, CredentialFrame, InstallReceipt, InstallRequest,
    ResourceReading, RestoreRequest, Result as AdapterResult, SandboxAdapter, SandboxSpec,
    SetupReceipt, WorkspaceReceipt, WorkspaceRemoveRequest, WorkspaceRequest,
    WorkspaceSetupRequest, WorktreeReceipt, WorktreeRef, WorktreeRequest,
};
use tokio::sync::mpsc;

#[derive(Default)]
pub(super) struct UnsupportedReceiver {
    pub(super) installed: Mutex<Option<DesktopOwnership>>,
}

#[async_trait::async_trait]
impl DesktopOwnedRuntime for UnsupportedReceiver {
    async fn challenge(&self, _: &RuntimeHandle) -> AdapterResult<DesktopOwnershipChallenge> {
        Ok(DesktopOwnershipChallenge {
            nonce: "nonce-1".into(),
            valid_for_ms: 10_000,
        })
    }

    async fn open(
        &self,
        _: &RuntimeHandle,
        owner: &DesktopOwnership,
        _: &DesktopOwnershipChallenge,
    ) -> AdapterResult<DesktopConnectionHandle> {
        *self.installed.lock().unwrap() = Some(owner.clone());
        Err(AdapterError::Unsupported(
            "desktop stream unsupported".into(),
        ))
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for MockDesktopAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::default()
    }

    fn desktop_ownership(&self, _: &RuntimeHandle) -> Option<&dyn DesktopOwnedRuntime> {
        match &self.mode {
            OpenMode::UnsupportedAfterInstall {
                receiver,
                expose_port: true,
            } => Some(receiver.as_ref()),
            OpenMode::UnsupportedAfterInstall {
                expose_port: false, ..
            } => None,
            _ => Some(self),
        }
    }

    async fn desktop_ownership_challenge(
        &self,
        handle: &RuntimeHandle,
    ) -> AdapterResult<DesktopOwnershipChallenge> {
        match &self.mode {
            OpenMode::UnsupportedAfterInstall { receiver, .. } => receiver.challenge(handle).await,
            _ => self.challenge(handle).await,
        }
    }

    async fn open_desktop_owned(
        &self,
        handle: &RuntimeHandle,
        owner: &DesktopOwnership,
        challenge: &DesktopOwnershipChallenge,
    ) -> AdapterResult<DesktopConnectionHandle> {
        let OpenMode::UnsupportedAfterInstall { receiver, .. } = &self.mode else {
            unreachable!("uses the runtime port");
        };
        receiver.open(handle, owner, challenge).await
    }

    async fn provision(&self, _: &SandboxSpec) -> AdapterResult<RuntimeHandle> {
        unreachable!()
    }
    async fn run_install(
        &self,
        _: &RuntimeHandle,
        _: &InstallRequest,
    ) -> AdapterResult<InstallReceipt> {
        unreachable!()
    }
    async fn deliver_credential(&self, _: &RuntimeHandle, _: CredentialFrame) -> AdapterResult<()> {
        unreachable!()
    }
    async fn prepare_workspace(
        &self,
        _: &RuntimeHandle,
        _: &WorkspaceRequest,
    ) -> AdapterResult<WorkspaceReceipt> {
        unreachable!()
    }
    async fn run_workspace_setup(
        &self,
        _: &RuntimeHandle,
        _: &WorkspaceSetupRequest,
    ) -> AdapterResult<SetupReceipt> {
        unreachable!()
    }
    async fn remove_workspace(
        &self,
        _: &RuntimeHandle,
        _: &WorkspaceRemoveRequest,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn add_worktree(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &WorktreeRequest,
    ) -> AdapterResult<WorktreeReceipt> {
        unreachable!()
    }
    async fn remove_worktree(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &WorktreeRef,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn materialize_agent_home(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentHomeRequest,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn remove_agent_home(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentHomeRemoveRequest,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn open_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: mpsc::Sender<ConversationUpdate>,
    ) -> AdapterResult<ConversationChannel> {
        unreachable!()
    }
    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        _: &str,
        _: mpsc::Sender<ConversationUpdate>,
    ) -> AdapterResult<ConversationChannel> {
        unreachable!()
    }
    async fn close_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentCloseRequest,
    ) -> AdapterResult<()> {
        unreachable!()
    }
    async fn capture_agent(
        &self,
        _: &RuntimeHandle,
        _: &AgentSlot,
    ) -> AdapterResult<ConversationSnapshot> {
        unreachable!()
    }
    async fn checkpoint(
        &self,
        _: &RuntimeHandle,
        _: &CheckpointRequest,
    ) -> AdapterResult<CheckpointReceipt> {
        unreachable!()
    }
    async fn restore(&self, _: &RuntimeHandle, _: &RestoreRequest) -> AdapterResult<()> {
        unreachable!()
    }
    async fn resources(&self, _: &RuntimeHandle) -> AdapterResult<ResourceReading> {
        unreachable!()
    }
    async fn teardown(&self, _: &RuntimeHandle) -> AdapterResult<()> {
        unreachable!()
    }
}
