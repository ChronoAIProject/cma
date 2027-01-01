use super::*;
use layer3_adapter::{
    AdapterCapabilities, AgentOpenRequest, ConversationChannel, ConversationUpdate,
    ResourceReading, Result as AdapterResult, SandboxAdapter, SandboxSpec,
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
impl SandboxAdapter<layer3_adapter::ConcreteSandboxAdapterTypes> for MockDesktopAdapter {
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
    async fn reconnect_agent(
        &self,
        _: &RuntimeHandle,
        _: u64,
        _: &AgentOpenRequest,
        retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: mpsc::Sender<ConversationUpdate>,
    ) -> AdapterResult<ConversationChannel> {
        unreachable!()
    }
    async fn resources(&self, _: &RuntimeHandle) -> AdapterResult<ResourceReading> {
        unreachable!()
    }
    async fn teardown(&self, _: &RuntimeHandle) -> AdapterResult<()> {
        unreachable!()
    }
}
