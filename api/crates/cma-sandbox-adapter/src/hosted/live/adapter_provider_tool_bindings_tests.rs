use super::*;
use crate::codex::{CodexAdapter, CodexSandboxSpec};
use crate::wire::RequestFrame;
use crate::{RuntimeOptions, SandboxAdapter, SandboxSpec, ToolProxyRequest};
use std::sync::Mutex;

type SourceCall = (RuntimeHandle, AgentOpenRequest, u64);

#[derive(Default)]
struct Source {
    binding: Mutex<Option<HostedProviderToolBinding>>,
    calls: Mutex<Vec<SourceCall>>,
}

#[async_trait::async_trait]
impl HostedProviderToolSource for Source {
    async fn resolve(
        &self,
        handle: &RuntimeHandle,
        request: &AgentOpenRequest,
        fence: u64,
    ) -> crate::Result<Option<HostedProviderToolBinding>> {
        self.calls
            .lock()
            .unwrap()
            .push((handle.clone(), request.clone(), fence));
        Ok(self.binding.lock().unwrap().clone())
    }

    async fn confirm_open(&self, _: &HostedProviderToolBinding, _: &str) -> crate::Result<()> {
        panic!("resolution cannot confirm a later Agent open");
    }
}

#[tokio::test]
async fn provider_tool_resolver_checks_the_live_binding_before_dispatch() {
    let (adapter, backend) = CodexAdapter::in_memory(CodexSandboxSpec::default());
    let request = AgentOpenRequest::new("tool-open", RuntimeOptions::default(), None);
    let unknown = RuntimeHandle::new("unknown");
    assert_eq!(
        adapter
            .hosted()
            .resolve_provider_tools(&unknown, &request, 7)
            .await,
        Ok(None),
    );

    let source = Arc::new(Source::default());
    let adapter = adapter.with_provider_tools(source.clone());
    assert_eq!(
        adapter
            .hosted()
            .resolve_provider_tools(&unknown, &request, 7)
            .await,
        Ok(None),
    );
    assert_eq!(
        *source.calls.lock().unwrap(),
        [(unknown, request.clone(), 7)]
    );
    assert!(backend.requests().await.is_empty());

    let handle = adapter
        .provision(&SandboxSpec {
            sandbox_id: "tool-sandbox".into(),
            ..SandboxSpec::default()
        })
        .await
        .unwrap();
    let proxy = ToolProxyRequest {
        sandbox_id: "tool-sandbox".into(),
        generation: 1,
        endpoint: "https://gateway.example.test/mcp".into(),
        credential_generation: 3,
    };
    let binding = |handle, request, fence, proxy| {
        HostedProviderToolBinding::new("a".repeat(64), handle, request, fence, proxy, None).unwrap()
    };
    let other_request = AgentOpenRequest::new("different-open", RuntimeOptions::default(), None);
    let scope_error = AdapterError::Rejected("provider tool attachment scope changed".into());
    let before = backend.requests().await.len();

    for invalid in [
        binding(
            RuntimeHandle::new("other"),
            request.clone(),
            7,
            proxy.clone(),
        ),
        binding(handle.clone(), other_request, 7, proxy.clone()),
        binding(handle.clone(), request.clone(), 8, proxy.clone()),
        binding(
            handle.clone(),
            request.clone(),
            7,
            ToolProxyRequest {
                sandbox_id: "another-sandbox".into(),
                ..proxy.clone()
            },
        ),
        binding(
            handle.clone(),
            request.clone(),
            7,
            ToolProxyRequest {
                generation: 2,
                ..proxy.clone()
            },
        ),
    ] {
        *source.binding.lock().unwrap() = Some(invalid);
        assert_eq!(
            adapter
                .hosted()
                .resolve_provider_tools(&handle, &request, 7)
                .await,
            Err(scope_error.clone()),
        );
        assert_eq!(backend.requests().await.len(), before);
    }

    *source.binding.lock().unwrap() =
        Some(binding(handle.clone(), request.clone(), 7, proxy.clone()));
    assert_eq!(
        adapter
            .hosted()
            .resolve_provider_tools(&handle, &request, 7)
            .await,
        Err(AdapterError::Unsupported(
            "this runtime has no credential tool proxy".into()
        )),
    );
    assert_eq!(
        &backend.requests().await[before..],
        &[(handle, RequestFrame::ToolProxyStatus(proxy))],
    );
}

#[test]
fn provider_tool_refusals_keep_the_original_rejected_errors() {
    for (refusal, text) in [
        (
            ProviderToolRefusal::ChangedScope,
            "provider tool attachment scope changed",
        ),
        (
            ProviderToolRefusal::UnexpectedReply,
            "runtime did not prove its tool endpoint",
        ),
    ] {
        assert_eq!(
            provider_tool_refusal(refusal),
            AdapterError::Rejected(text.into())
        );
    }
}
