//! Layer 3 supplies its private provider binding and diagnostics. The lower driver owns admission and dispatch.
use super::{HostedAdapter, RuntimeState};
use crate::file_read_diagnostics::{measure, Stage};
use crate::hosted_files::{self as files, Access, FileState};
use crate::{AdapterError, Result, RuntimeHandle};

struct Receiver<'a> {
    adapter: &'a HostedAdapter,
    handle: &'a RuntimeHandle,
}

impl FileState for RuntimeState {
    type Home = crate::HomeVolumeAttachment;
    // formal: no decision — Borrow the original retained Sandbox identity and generation.
    fn identity(&self) -> (&str, u64) {
        (&self.provision.sandbox_id, self.provision.generation)
    }
    // formal: no decision — Borrow the optional original Home without modifying its presence.
    fn home(&self) -> Option<&Self::Home> {
        self.home_volume.as_deref()
    }
    // formal: no decision — Borrow the policy from the original supplied Home.
    fn policy(home: &Self::Home) -> &cma_runtime_wire::home_volume::HomeVolumePolicy {
        &home.request.policy
    }
}

impl Access for Receiver<'_> {
    type State = RuntimeState;
    type Error = AdapterError;
    // formal: blocked — Read the original retained state. | Async state mutex | Use the exact handle and retain the original state or absence error. | hosted::live::adapter::filesystem::tests::live_receiver_keeps_the_original_read_ports
    async fn known(&self) -> Result<RuntimeState> {
        self.adapter.known_state(self.handle).await
    }
    // formal: blocked — Observe the original runtime status. | Async status driver | Forward the supplied handle without replacing its state or the original result. | hosted::live::adapter::filesystem::tests::live_receiver_keeps_the_original_read_ports
    async fn status(&self) -> Result<crate::RuntimeStatus> {
        self.adapter.inspect_runtime_status(self.handle).await
    }
    // formal: blocked — Send the original control frame. | Async runtime transport | Forward the original handle and frame to the checked exchange. | hosted::live::adapter::filesystem::tests::live_receiver_keeps_the_original_read_ports
    async fn exchange(
        &self,
        frame: crate::wire::RequestFrame,
    ) -> Result<crate::wire::ResponseFrame> {
        self.adapter.exchange(self.handle, frame).await
    }
    // formal: blocked — Read under the supplied provider binding. | Async provider read | Forward the exact original Home, handle and request to the backend. | hosted::live::adapter::filesystem::tests::live_receiver_keeps_the_original_read_ports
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
    // formal: blocked — Measure the original status Future. | Contract diagnostics and async status driver | Preserve the status result under the RuntimeStatus stage. | hosted::live::adapter::filesystem::tests::live_receiver_keeps_the_original_read_ports
    async fn read_status(&self) -> Result<crate::RuntimeStatus> {
        measure(Stage::RuntimeStatus, self.status()).await
    }
    // formal: blocked — Measure the original read exchange Future. | Contract diagnostics and async exchange | Preserve the original handle, frame and result under the RuntimeRead stage. | hosted::live::adapter::filesystem::tests::live_receiver_keeps_the_original_read_ports
    async fn read_exchange(
        &self,
        frame: crate::wire::RequestFrame,
    ) -> Result<crate::wire::ResponseFrame> {
        measure(Stage::RuntimeRead, self.exchange(frame)).await
    }
    // formal: blocked — Validate content on the actual Wire receipt. | Wire Base64 and SHA-256 and Contract diagnostics | Propagate the original content error and return unit only after successful receipt validation. | hosted::live::adapter::filesystem::tests::live_receiver_keeps_the_original_read_ports
    async fn check_content(&self, receipt: &crate::AgentFileReadReceipt) -> Result<()> {
        measure(Stage::ReceiptValidation, async { receipt.content() }).await?;
        Ok(())
    }
}

#[async_trait::async_trait]
impl crate::BrowserAdapter for HostedAdapter {
    // formal: blocked — Serve the original browser control request. | Async provider driver | Forward the supplied request and same handle to hosted_files without a separate admission path. | hosted::live::adapter::filesystem::tests::live_filesystem_and_browser_keep_the_supplied_handle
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
    // formal: blocked — Serve the original browser request. | Async provider driver | Forward the supplied request and same handle to hosted_files without a separate admission path. | hosted::live::adapter::filesystem::tests::live_filesystem_and_browser_keep_the_supplied_handle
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
    // formal: blocked — Serve the original file list request. | Async provider driver | Forward the supplied request and same handle to hosted_files without a separate admission path. | hosted::live::adapter::filesystem::tests::live_filesystem_and_browser_keep_the_supplied_handle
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
    // formal: blocked — Serve the original read request. | Async provider driver | Forward the supplied request and same handle to hosted_files without a separate admission path. | hosted::live::adapter::filesystem::tests::live_filesystem_and_browser_keep_the_supplied_handle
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
    // formal: blocked — Serve the original write request. | Async provider driver | Forward the supplied request and same handle to hosted_files without a separate admission path. | hosted::live::adapter::filesystem::tests::live_filesystem_and_browser_keep_the_supplied_handle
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
    // formal: blocked — Serve the original delete request. | Async provider driver | Forward the supplied request and same handle to hosted_files without a separate admission path. | hosted::live::adapter::filesystem::tests::live_filesystem_and_browser_keep_the_supplied_handle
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
    // formal: blocked — Serve the original rename request. | Async provider driver | Forward the supplied request and same handle to hosted_files without a separate admission path. | hosted::live::adapter::filesystem::tests::live_filesystem_and_browser_keep_the_supplied_handle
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex::{CodexAdapter, CodexSandboxSpec};
    use crate::hosted::live::deployment::ProviderIdentity;
    use crate::{
        BrowserAdapter, HomeVolumeAttachment, HomeVolumeMode, HomeVolumePolicy, HomeVolumeReceipt,
        HomeVolumeRequest, SandboxAdapter,
    };
    use cma_runtime_wire::{
        agent_filesystem::*,
        browser::{BrowserOperation, BrowserRequest},
        browser_control::{BrowserControlCommand, BrowserControlRequest},
        wire::RequestFrame,
        AgentSlot,
    };

    fn home() -> HomeVolumeAttachment {
        HomeVolumeAttachment {
            request: HomeVolumeRequest {
                scope: None,
                volume_id: "home".into(),
                sandbox_id: "sandbox".into(),
                policy: HomeVolumePolicy {
                    mode: HomeVolumeMode::NativeVctFullHomeV2,
                    storage_class: "storage".into(),
                    capacity_gib: 4,
                    template_name: "template".into(),
                    template_generation: "generation".into(),
                },
            },
            receipt: HomeVolumeReceipt {
                native_authority: None,
                volume_id: "home".into(),
                request_sha256: "a".repeat(64),
                storage_reference: "disk".into(),
                storage_generation: "original".into(),
            },
        }
    }

    fn read_request() -> AgentFileReadRequest {
        AgentFileReadRequest {
            owner_access: false,
            protected_paths: vec![],
            sandbox_id: "sandbox".into(),
            runtime_generation: 7,
            boot_id: "a".repeat(32),
            home_identity: None,
            path: "file".into(),
            max_bytes: 64,
        }
    }

    #[tokio::test]
    async fn live_receiver_keeps_the_original_read_ports() {
        let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let adapter = adapter.hosted();
        let handle = RuntimeHandle::new("missing");
        let receiver = Receiver {
            adapter,
            handle: &handle,
        };
        let unavailable = AdapterError::Unavailable("unknown runtime missing".into());
        assert_eq!(receiver.known().await.unwrap_err(), unavailable);
        assert_eq!(receiver.status().await.unwrap_err(), unavailable);
        assert_eq!(receiver.read_status().await.unwrap_err(), unavailable);
        assert!(backend.requests().await.is_empty());

        let state = RuntimeState {
            own_credential: false,
            home_directory: "/home/cma".into(),
            provision: ProviderIdentity {
                sandbox_id: "sandbox".into(),
                generation: 7,
                image_sha256: "image".into(),
                spec_fingerprint: "spec".into(),
                runtime_contract: "contract".into(),
            },
            home_volume: Some(Box::new(home())),
        };
        adapter
            .states
            .lock()
            .await
            .insert(handle.clone(), state.clone());
        let loaded = receiver.known().await.unwrap();
        assert_eq!(loaded, state);
        assert_eq!(FileState::identity(&loaded), ("sandbox", 7));
        let selected = FileState::home(&loaded).unwrap();
        assert!(std::ptr::eq(
            selected,
            loaded.home_volume.as_deref().unwrap()
        ));
        assert!(std::ptr::eq(
            <RuntimeState as FileState>::policy(selected),
            &selected.request.policy
        ));
        let request = read_request();
        assert!(receiver
            .read_bound(selected, &request)
            .await
            .unwrap()
            .is_none());
        let frame = RequestFrame::ReadAgentFile(request);
        assert_eq!(
            receiver.exchange(frame.clone()).await.unwrap_err(),
            unavailable
        );
        assert_eq!(
            receiver.read_exchange(frame.clone()).await.unwrap_err(),
            unavailable
        );
        assert_eq!(
            backend.requests().await,
            [(handle.clone(), frame.clone()), (handle.clone(), frame)]
        );

        let mut receipt = AgentFileReadReceipt {
            path: "file".into(),
            size_bytes: 0,
            sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into(),
            content_base64: String::new(),
        };
        assert_eq!(receiver.check_content(&receipt).await, Ok(()));
        receipt.sha256 = "0".repeat(64);
        let expected = AdapterError::Rejected("runtime returned an invalid file digest".into());
        assert_eq!(receiver.check_content(&receipt).await, Err(expected));
    }

    #[tokio::test]
    async fn live_filesystem_and_browser_keep_the_supplied_handle() {
        let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
        let adapter = adapter.hosted();
        let handle = RuntimeHandle::new("missing");
        let expected = Some(AdapterError::Unavailable("unknown runtime missing".into()));
        let read = read_request();
        let list = AgentFileListRequest {
            owner_access: false,
            protected_paths: vec![],
            sandbox_id: "sandbox".into(),
            runtime_generation: 7,
            boot_id: read.boot_id.clone(),
            path: "file".into(),
        };
        let write = AgentFileWriteRequest {
            owner_access: false,
            protected_paths: vec![],
            sandbox_id: "sandbox".into(),
            runtime_generation: 7,
            boot_id: read.boot_id.clone(),
            path: "file".into(),
            expected_sha256: None,
            content_base64: String::new(),
            directory: false,
        };
        let delete = AgentFileDeleteRequest {
            owner_access: false,
            protected_paths: vec![],
            sandbox_id: "sandbox".into(),
            runtime_generation: 7,
            boot_id: read.boot_id.clone(),
            path: "file".into(),
            recursive: false,
        };
        let rename = AgentFileRenameRequest {
            owner_access: false,
            protected_paths: vec![],
            sandbox_id: "sandbox".into(),
            runtime_generation: 7,
            boot_id: read.boot_id.clone(),
            path: "file".into(),
            new_path: "new".into(),
        };
        let browser = BrowserRequest {
            sandbox_id: "sandbox".into(),
            runtime_generation: 7,
            boot_id: read.boot_id.clone(),
            agent_id: AgentSlot::new("agent"),
            operation: BrowserOperation::Status,
            observer: None,
            context_id: None,
        };
        let control = BrowserControlRequest {
            sandbox_id: "sandbox".into(),
            runtime_generation: 7,
            boot_id: read.boot_id.clone(),
            agent_id: AgentSlot::new("agent"),
            context_id: None,
            actor: "owner".into(),
            client_id: "client".into(),
            command: BrowserControlCommand::Status,
            operation_id: None,
            expected_revision: None,
            lease_token: None,
            input: None,
        };
        assert_eq!(
            adapter.list_agent_files(&handle, &list).await.err(),
            expected
        );
        assert_eq!(
            adapter.read_agent_file(&handle, &read).await.err(),
            expected
        );
        assert_eq!(
            adapter.write_agent_file(&handle, &write).await.err(),
            expected
        );
        assert_eq!(
            adapter.delete_agent_file(&handle, &delete).await.err(),
            expected
        );
        assert_eq!(
            adapter.rename_agent_file(&handle, &rename).await.err(),
            expected
        );
        assert_eq!(
            BrowserAdapter::browser(adapter, &handle, &browser)
                .await
                .err(),
            expected
        );
        assert_eq!(
            adapter.browser_control(&handle, &control).await.err(),
            expected
        );
        assert!(backend.requests().await.is_empty());
    }
}
