use super::*;
use l3::hosted::{HostedControlTransport, NativeRuntimeTransport, ProviderHostedControlTransport};
use l3::wire::ResponseFrame;

#[derive(Clone)]
pub(super) struct FileBackend(pub l3::agent_sandbox::AgentSandboxClient);

#[async_trait::async_trait]
impl HostedBackend for FileBackend {
    async fn provision(
        &self,
        _: l3::provider::ProviderSandboxRequest,
    ) -> l3::Result<l3::RuntimeHandle> {
        Ok(l3::RuntimeHandle::new(HANDLE))
    }

    async fn exchange(
        &self,
        handle: &l3::RuntimeHandle,
        request: RequestFrame,
    ) -> l3::Result<ResponseFrame> {
        // Force a cache miss for each frame so both status and file negotiation
        // see the scripted failures and share the request's single retry.
        let transport = ProviderHostedControlTransport::for_agent_sandbox_with_transport(
            self.0.clone(),
            NativeRuntimeTransport::KubernetesExec,
        )?;
        transport
            .bind_native_runtime(handle, SANDBOX, &"a".repeat(64))
            .await?;
        transport.exchange(handle, request).await
    }

    async fn teardown(&self, _: &l3::RuntimeHandle) -> l3::Result<()> {
        panic!("file reads do not tear down a runtime")
    }
}

pub(super) struct Home(pub l3::HomeVolumeAttachment);

#[async_trait::async_trait]
impl l3::HomeVolumeStore for Home {
    async fn inventory(&self) -> l3::Result<Vec<l3::HomeVolumeAttachment>> {
        Ok(vec![self.0.clone()])
    }

    async fn prepare(&self, _: &l3::HomeVolumeRequest) -> l3::Result<l3::HomeVolumeReceipt> {
        panic!("the fixture volume is already allocated")
    }

    async fn verify(&self, home: &l3::HomeVolumeAttachment) -> l3::Result<()> {
        assert_eq!(home, &self.0);
        Ok(())
    }

    async fn remove(
        &self,
        _: &l3::HomeVolumeRequest,
        _: Option<&l3::HomeVolumeReceipt>,
    ) -> l3::Result<()> {
        panic!("file reads do not remove a volume")
    }
}
