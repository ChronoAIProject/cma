//! Layer 3 supplies its private provider binding and diagnostics. The lower driver owns admission and dispatch.
use super::{HostedAdapter, RuntimeState};
use crate::file_read_diagnostics::{measure, Stage};
use crate::{AdapterError, Result, RuntimeHandle};
use cma_sandbox_adapter::hosted_files::{self as files, Access, FileState};

struct Receiver<'a> {
    adapter: &'a HostedAdapter,
    handle: &'a RuntimeHandle,
}

impl FileState for RuntimeState {
    type Home = crate::HomeVolumeAttachment;
    fn identity(&self) -> (&str, u64) {
        (&self.provision.sandbox_id, self.provision.generation)
    }
    fn home(&self) -> Option<&Self::Home> {
        self.home_volume.as_deref()
    }
    fn policy(home: &Self::Home) -> &cma_runtime_wire::home_volume::HomeVolumePolicy {
        &home.request.policy
    }
}

impl Access for Receiver<'_> {
    type State = RuntimeState;
    type Error = AdapterError;
    async fn known(&self) -> Result<RuntimeState> {
        self.adapter.known_state(self.handle).await
    }
    async fn status(&self) -> Result<crate::RuntimeStatus> {
        self.adapter.inspect_runtime_status(self.handle).await
    }
    async fn exchange(
        &self,
        frame: crate::wire::RequestFrame,
    ) -> Result<crate::wire::ResponseFrame> {
        self.adapter.exchange(self.handle, frame).await
    }
    async fn read_bound(
        &self,
        home: &crate::HomeVolumeAttachment,
        request: &crate::AgentFileReadRequest,
    ) -> Result<Option<crate::AgentFileReadReceipt>> {
        self.adapter
            .backend
            .read_file_with_binding(self.handle, home, request)
            .await
    }
    async fn read_status(&self) -> Result<crate::RuntimeStatus> {
        measure(Stage::RuntimeStatus, self.status()).await
    }
    async fn read_exchange(
        &self,
        frame: crate::wire::RequestFrame,
    ) -> Result<crate::wire::ResponseFrame> {
        measure(Stage::RuntimeRead, self.exchange(frame)).await
    }
    async fn check_content(&self, receipt: &crate::AgentFileReadReceipt) -> Result<()> {
        measure(Stage::ReceiptValidation, async { receipt.content() }).await?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl crate::BrowserAdapter for HostedAdapter {
    async fn browser_control(
        &self,
        handle: &RuntimeHandle,
        request: &crate::BrowserControlRequest,
    ) -> Result<crate::BrowserControlReceipt> {
        files::browser_control(
            &Receiver {
                adapter: self,
                handle,
            },
            request,
        )
        .await
    }
    async fn browser(
        &self,
        handle: &RuntimeHandle,
        request: &crate::BrowserRequest,
    ) -> Result<crate::BrowserReceipt> {
        files::browser(
            &Receiver {
                adapter: self,
                handle,
            },
            request,
        )
        .await
    }
}
impl HostedAdapter {
    pub(super) async fn list_files(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileListRequest,
    ) -> Result<crate::AgentFileListReceipt> {
        files::list_files(
            &Receiver {
                adapter: self,
                handle,
            },
            request,
        )
        .await
    }
    pub(super) async fn read_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileReadRequest,
    ) -> Result<crate::AgentFileReadReceipt> {
        files::read_file(
            &Receiver {
                adapter: self,
                handle,
            },
            request,
        )
        .await
    }
    pub(super) async fn write_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileWriteRequest,
    ) -> Result<crate::AgentFileWriteReceipt> {
        files::write_file(
            &Receiver {
                adapter: self,
                handle,
            },
            request,
        )
        .await
    }
    pub(super) async fn delete_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileDeleteRequest,
    ) -> Result<crate::AgentFileDeleteReceipt> {
        files::delete_file(
            &Receiver {
                adapter: self,
                handle,
            },
            request,
        )
        .await
    }
    pub(super) async fn rename_file(
        &self,
        handle: &RuntimeHandle,
        request: &crate::AgentFileRenameRequest,
    ) -> Result<crate::AgentFileRenameReceipt> {
        files::rename_file(
            &Receiver {
                adapter: self,
                handle,
            },
            request,
        )
        .await
    }
}
