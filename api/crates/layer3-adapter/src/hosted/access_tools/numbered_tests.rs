use super::*;
use crate::hosted::memory::lifecycle_tests::{bootstrap_request, fixture, open_request};
use crate::{RuntimeOptions, SandboxAdapter};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Source(Mutex<Vec<(String, String, Option<String>)>>);

#[async_trait::async_trait]
impl HostedAccessToolSource for Source {
    async fn resolve(
        &self,
        _: &RuntimeHandle,
        _: &AgentOpenRequest,
        _: u64,
    ) -> crate::Result<Option<HostedAccessToolBinding>> {
        panic!("numbered Open must carry the typed dispatch identity");
    }

    async fn confirm_open(&self, _: &HostedAccessToolBinding, _: &str) -> crate::Result<()> {
        panic!("numbered Open must carry the same dispatch identity to confirmation");
    }

    async fn resolve_numbered(
        &self,
        runtime: &RuntimeHandle,
        open: &NumberedAccessToolOpen<'_>,
    ) -> crate::Result<Option<HostedAccessToolBinding>> {
        self.0.lock().unwrap().push((
            open.attachment.operation_id.clone(),
            open.payload_sha256.to_owned(),
            None,
        ));
        HostedAccessToolBinding::new(
            "https://control.example.test",
            format!("cma_at_{}", "0".repeat(64)).into(),
            runtime.clone(),
            open.attachment,
            open.authority_fence,
            None,
        )
        .map(Some)
    }

    async fn confirm_numbered_open(
        &self,
        _: &HostedAccessToolBinding,
        open: &NumberedAccessToolOpen<'_>,
        conversation: &str,
    ) -> crate::Result<()> {
        self.0.lock().unwrap().push((
            open.attachment.operation_id.clone(),
            open.payload_sha256.to_owned(),
            Some(conversation.to_owned()),
        ));
        Ok(())
    }
}

struct LegacySource;

#[async_trait::async_trait]
impl HostedAccessToolSource for LegacySource {
    async fn resolve(
        &self,
        _: &RuntimeHandle,
        _: &AgentOpenRequest,
        _: u64,
    ) -> crate::Result<Option<HostedAccessToolBinding>> {
        panic!("numbered Open must not invoke legacy enrollment");
    }

    async fn confirm_open(&self, _: &HostedAccessToolBinding, _: &str) -> crate::Result<()> {
        panic!("numbered Open must not invoke legacy enrollment confirmation");
    }
}

#[tokio::test]
async fn numbered_open_confirms_only_the_exact_runtime_receipt() {
    let (adapter, backend, handle, receiver) = fixture().await;
    backend.record_receiver_observations();
    let source = Arc::new(Source::default());
    let adapter = adapter.with_access_tools(source.clone());
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "numbered-access"))
        .await
        .unwrap();
    let request = open_request(&receiver, "agent-1");
    let effect = request.request.rt_op_id.clone();
    let digest = numbered_payload_digest(&request.request).unwrap();
    let options = RuntimeOptions {
        slot: request.request.resources.agent_id.clone(),
        working_directory: "/home/cma/main/.worktrees/agent-1".into(),
        home_directory: "/home/cma/agents/agent-1".into(),
        ..RuntimeOptions::default()
    };
    let wrong = AgentOpenRequest::new("wrong-effect", options.clone(), None);
    let refused =
        with_numbered_access_tool_request(wrong, adapter.open_agent_complete(&handle, &request))
            .await;
    assert!(matches!(refused, Err(AdapterError::Rejected(_))));
    assert!(source.0.lock().unwrap().is_empty());
    assert!(backend.open_agent_complete_observations().is_empty());

    let original = AgentOpenRequest::new(effect.clone(), options, None);
    let response =
        with_numbered_access_tool_request(original, adapter.open_agent_complete(&handle, &request))
            .await
            .unwrap();
    let observations = backend.open_agent_complete_observations();
    assert_eq!(observations.len(), 1);
    let dispatched = &observations[0].request;
    assert_eq!(dispatched.request, request.request);
    assert_eq!(dispatched.provenance, request.provenance);
    assert_eq!(dispatched.authority_fence, request.authority_fence);
    let server = dispatched
        .startup_access_tool
        .as_ref()
        .unwrap()
        .mcp_server()
        .unwrap();
    assert_eq!(server["name"], "cma_access");
    assert_eq!(response.receipt.rt_op_id, effect);
    assert_eq!(
        *source.0.lock().unwrap(),
        vec![
            (effect.clone(), digest.clone(), None),
            (
                effect,
                digest,
                Some(response.receipt.conversation_id.0.to_string())
            ),
        ]
    );
    assert!(request.startup_access_tool.is_none());
}

#[tokio::test]
async fn numbered_open_allows_a_source_without_numbered_enrollment() {
    let (adapter, backend, handle, receiver) = fixture().await;
    backend.record_receiver_observations();
    let adapter = adapter.with_access_tools(Arc::new(LegacySource));
    adapter
        .bootstrap_runtime(&handle, &bootstrap_request(&receiver, "numbered-access"))
        .await
        .unwrap();
    let request = open_request(&receiver, "agent-1");
    let attachment = AgentOpenRequest::new(
        request.request.rt_op_id.clone(),
        RuntimeOptions {
            slot: request.request.resources.agent_id.clone(),
            working_directory: "/home/cma/main/.worktrees/agent-1".into(),
            home_directory: "/home/cma/agents/agent-1".into(),
            ..RuntimeOptions::default()
        },
        None,
    );
    let response = with_numbered_access_tool_request(
        attachment,
        adapter.open_agent_complete(&handle, &request),
    )
    .await
    .unwrap();
    assert_eq!(response.receipt.rt_op_id, request.request.rt_op_id);
    let observations = backend.open_agent_complete_observations();
    assert_eq!(observations.len(), 1);
    assert_eq!(observations[0].request, request);
}
